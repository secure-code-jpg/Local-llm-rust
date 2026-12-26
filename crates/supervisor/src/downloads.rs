//! One portal owner, one bounded control queue. Only a disk worker touches
//! payload bytes. UI cancellation and portal exits never wait on disk or HTTP.
#[path = "cpu.rs"]
mod cpu;
#[path = "idle.rs"]
mod idle;

use crate::Portal;
use gio::glib;
use local_llm_core::{
    Action, Command, Event, Id, Model, NetworkCommand, Review, State, Transfer,
    cpu::{Attempt, Client, Notice, Reply, Request as CpuRequest},
    downloads::{
        Download, DownloadReply, FRAME, Local, MODELS, Operation, Problem, Progress, Request,
        Status, send,
    },
    search::{Outcome, Spec},
    wire,
};
use sandbox::{Result, Role};
use std::{
    io::{self, ErrorKind, PipeWriter},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};
use storage::{Models, Staged, Store, artifact};

const IDLE: Duration = Duration::from_secs(60);
const EXIT: Duration = Duration::from_secs(3);

enum Signal {
    Ui(Request),
    Search(Id, u64, Spec),
    CancelSearch(u64),
    SearchResult(Id, Outcome),
    Cpu(CpuRequest),
    Background(Id, bool),
    Wake,
    Output(Id, Attempt, Reply),
    Lost(Id, Attempt),
    Closed,
    Invalid,
    Prepared,
    Bytes(u64),
    Done(std::result::Result<Staged, Problem>),
}

fn notify(sender: &SyncSender<Signal>, event: Signal) {
    if sender.send(event).is_ok() {
        glib::MainContext::default().wakeup();
    }
}

fn problem(error: io::Error) -> Problem {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Problem::DiskFull,
        ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe => Problem::Network,
        ErrorKind::Interrupted => Problem::Cancelled,
        ErrorKind::InvalidData => Problem::Integrity,
        _ => Problem::Storage,
    }
}

fn local(models: &Models, id: Model) -> io::Result<Local> {
    if models.present(id)? {
        Ok(Local::Present)
    } else if let Some(offset) = models.resumable(id)? {
        Ok(Local::Partial(offset))
    } else {
        // A crash after the last byte can leave a full but uncommitted file.
        // Never activate it or count its space against another attempt.
        models.discard_partial(id)?;
        Ok(Local::Absent)
    }
}

// The pipe reader can revoke a transfer even while the portal owner
// blocks in Spawn. Inventory revisions start at zero and never wrap.
struct Approvals {
    search: AtomicU64,
    download: AtomicU64,
}

const REVOKED: u64 = u64::MAX;

impl Approvals {
    fn new() -> Self {
        Self {
            search: AtomicU64::new(0),
            download: AtomicU64::new(REVOKED),
        }
    }

    fn revoke(&self) {
        self.search.store(0, Ordering::Release);
        self.download.store(REVOKED, Ordering::Release);
    }

    fn take_download(&self, revision: u64) -> bool {
        revision != REVOKED
            && self
                .download
                .compare_exchange(revision, REVOKED, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
    }

    fn dispatch(
        &self,
        revision: u64,
        input: PipeWriter,
        job: Download,
    ) -> std::result::Result<(), Problem> {
        if !self.take_download(revision) {
            return Err(Problem::Cancelled);
        }
        // One atomic request into an empty pipe. On failure the owner
        // still has the PID and must supervise termination.
        send(input, &Operation::Download(job)).map_err(|_| Problem::Network)
    }
}

struct Session<'a> {
    portal: &'a Portal,
    core: State,
    status: Status,
    alarm: Option<idle::Alarm>,
    background: bool,
    locked: bool,
    closed: bool,
    output: SyncSender<Notice>,
    cancel_load: Arc<AtomicBool>,
    approvals: Arc<Approvals>,
    sender: SyncSender<Signal>,
    events: Receiver<Signal>,
}

impl Session<'_> {
    fn update(&mut self) -> Result<()> {
        self.output
            .try_send(Notice::Inventory(self.status))
            .map_err(|_| "UI status pipe unavailable")
    }

    fn lock(&mut self, locked: bool) {
        self.locked = locked;
        let _ = self.core.apply(Duration::ZERO, Action::LockOffline(locked));
    }

    fn run(&mut self, mut store: Store) -> Result<()> {
        for model in MODELS {
            self.status.files[model as usize] =
                local(store.parts().0, model).map_err(|_| "invalid model store")?;
        }
        self.update()?;
        let mut last = None;
        while !self.closed {
            match self.events.recv().map_err(|_| "lost UI")? {
                Signal::Closed => break,
                Signal::Cpu(CpuRequest {
                    command: Command::Load { generation, model },
                    vulkan,
                    ..
                }) if last.is_none_or(|prior| generation > prior) => {
                    last = Some(generation);
                    self.infer(store.parts().0, generation, model, vulkan)?;
                    continue;
                }
                // Only stale data or cancellation may trail a confirmed exit.
                Signal::Search(..)
                | Signal::CancelSearch(_)
                | Signal::SearchResult(..)
                | Signal::Background(..)
                | Signal::Wake
                | Signal::Output(..)
                | Signal::Lost(..)
                | Signal::Cpu(CpuRequest {
                    command: Command::Stop { .. } | Command::Shutdown(_),
                    ..
                }) => continue,
                Signal::Cpu(CpuRequest {
                    command: Command::Run { generation, .. },
                    ..
                }) if last == Some(generation) => continue,
                Signal::Ui(Request::Lock(locked)) => {
                    self.lock(locked);
                    continue;
                }
                Signal::Ui(Request::Delete { revision, model })
                    if revision == self.status.revision =>
                {
                    let models = store.parts().0;
                    let result = models.discard_partial(model).and_then(|()| {
                        if models.present(model)? {
                            models.delete(model)?;
                        }
                        Ok(())
                    });
                    self.status.problem = result.err().map(problem);
                    self.status.files[model as usize] =
                        local(models, model).map_err(|_| "invalid model store")?;
                }
                Signal::Ui(Request::Download {
                    revision,
                    model,
                    offset,
                }) if revision == self.status.revision => {
                    let current = self.status.files[model as usize];
                    if self.locked || !self.status.permitted {
                        self.status.problem = Some(Problem::Offline);
                    } else if matches!(current, Local::Absent | Local::Partial(_))
                        && (offset == 0 || current == Local::Partial(offset))
                    {
                        let id = self
                            .core
                            .review(Review::Download { model, offset })
                            .map_err(|_| "invalid approval")?;
                        store = self.attempt(store, id, Download { model, offset })?;
                    } else {
                        self.status.problem = Some(Problem::Integrity);
                    }
                }
                Signal::Ui(_) => continue, // stale request or late Cancel
                _ => return Err("invalid UI protocol"),
            }
            self.status.revision = self
                .status
                .revision
                .checked_add(1)
                .ok_or("revision exhausted")?;
            if !self.closed {
                self.update()?;
            }
        }
        Ok(())
    }

    fn start(&mut self, id: Id, data: PipeWriter) -> Result<(u32, Option<Problem>)> {
        let out = self.core.apply(Duration::ZERO, Action::Approve(id));
        let Some(NetworkCommand::Start(job)) = out.network else {
            return Err("approval revoked");
        };
        let Review::Download { model, offset } = job.review else {
            return Err("wrong job");
        };
        let (read, input) = io::pipe().map_err(|_| "request pipe")?;
        let pid = self
            .portal
            .spawn(Role::Transfer, read, data, crate::portal::silent()?, None)?;
        let result =
            self.approvals
                .dispatch(self.status.revision, input, Download { model, offset });
        Ok((pid, result.err()))
    }

    fn attempt(&mut self, mut store: Store, id: Id, job: Download) -> Result<Store> {
        let Download { model, offset } = job;
        self.status.active = Some(Progress {
            model,
            received: offset,
        });
        self.status.problem = None;
        self.update()?;
        let (mut data, write) = io::pipe().map_err(|_| "model pipe")?;
        let exit_pipe = data.try_clone().map_err(|_| "transfer exit pipe")?;
        let mut writer = Some(write);
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let sender = self.sender.clone();
        let disk = std::thread::spawn(move || {
            let mut last = Instant::now();
            let mut rejection = None;
            let result = store.parts().0.stage(
                model,
                offset,
                || {
                    notify(&sender, Signal::Prepared);
                    // Read exactly the prelude, leaving the first model byte in the pipe.
                    match wire::read::<DownloadReply>(&mut data, &mut [0; FRAME]) {
                        Ok(DownloadReply(Ok(headers))) => return Ok((headers, data)),
                        Ok(DownloadReply(Err(reason))) => {
                            rejection = Some(Problem::Download(reason))
                        }
                        Err(_) => rejection = Some(Problem::Helper),
                    }
                    Err(ErrorKind::InvalidData.into())
                },
                || cancelled.load(Ordering::Relaxed),
                |received| {
                    if last.elapsed() >= Duration::from_millis(200)
                        || received == artifact(model).bytes
                    {
                        notify(&sender, Signal::Bytes(received));
                        last = Instant::now();
                    }
                },
            );
            let result = result.map_err(|error| rejection.unwrap_or_else(|| problem(error)));
            notify(&sender, Signal::Done(result));
            store
        });

        let start = Instant::now();
        let mut limit = start + Duration::from_secs(7200);
        let mut pid = None;
        let mut exit = None;
        let mut staged = None;
        let mut stopping = false;
        let mut failure = None;
        let context = glib::MainContext::default();
        loop {
            // Dispatch pending portal signals even when the UI is busy.
            context.iteration(false);
            if let Some(child) = pid
                && let Some(status) = self.portal.take_exit(child)?
            {
                pid = None;
                exit = Some(status);
                if status != 0 {
                    failure.get_or_insert(Problem::Network);
                }
            }
            let now = Instant::now();
            let overall = self
                .core
                .transfer_timer()
                .map_or(Duration::from_secs(7200), |timer| timer.at);
            if now >= limit || now.duration_since(start) >= overall {
                if stopping && now >= limit {
                    return Err("transfer shutdown unconfirmed");
                }
                failure.get_or_insert(Problem::Timeout);
            }
            if failure.is_some() && !stopping {
                stopping = true;
                stop.store(true, Ordering::Relaxed);
                let _ = self.core.apply(start.elapsed(), Action::Cancel(id));
                writer.take(); // unblock a prepared reader even if no child started
                if let Some(child) = pid {
                    self.portal.terminate(child)?;
                }
                limit = now + EXIT;
            }
            match self.events.try_recv() {
                Ok(Signal::Prepared) => {
                    if let Some(data) = writer.take() {
                        let (child, error) = self.start(id, data)?;
                        pid = Some(child);
                        failure = error;
                        limit = Instant::now() + IDLE;
                    }
                }
                Ok(Signal::Bytes(received)) if !stopping => {
                    limit = Instant::now() + IDLE;
                    self.status.active = Some(Progress { model, received });
                    self.update()?;
                }
                Ok(Signal::Done(result)) => {
                    // Portal exit and the disk thread can arrive in either order.
                    if let Err(reason) = &result
                        && matches!(failure, None | Some(Problem::Network))
                    {
                        failure = Some(*reason);
                    }
                    staged = Some(result);
                    if !stopping {
                        limit = Instant::now() + EXIT;
                    }
                }
                Ok(Signal::Ui(Request::Lock(locked))) => {
                    self.lock(locked);
                    if locked {
                        failure = Some(Problem::Cancelled);
                    }
                }
                Ok(Signal::Ui(Request::Cancel { revision }))
                    if revision == self.status.revision =>
                {
                    failure = Some(Problem::Cancelled);
                }
                Ok(Signal::Closed) => {
                    self.closed = true;
                    failure = Some(Problem::Cancelled);
                }
                Ok(Signal::Cpu(_) | Signal::Invalid) | Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("invalid control pipe");
                }
                Ok(_) => (),
                // Process any already queued Cancel, Lock or UI loss before publication.
                Err(mpsc::TryRecvError::Empty) if staged.is_some() && pid.is_none() => break,
                Err(mpsc::TryRecvError::Empty) => {
                    let wake = if stopping {
                        limit
                    } else {
                        limit.min(start + overall)
                    };
                    let timeout = glib::timeout_source_new(
                        wake.saturating_duration_since(Instant::now())
                            .max(Duration::from_millis(1)),
                        None,
                        glib::Priority::DEFAULT,
                        || glib::ControlFlow::Break,
                    );
                    timeout.attach(Some(&context));
                    context.iteration(true);
                    timeout.destroy();
                }
            }
        }

        // On cancellation or malformed headers the disk reader can stop
        // before EOF. A launcher exit alone cannot release the helper slot.
        if exit.is_some() {
            crate::portal::confirm_closed(
                &exit_pipe,
                limit.saturating_duration_since(Instant::now()).min(EXIT),
            )?;
        }
        let mut store = disk.join().map_err(|_| "storage stopped")?;
        let models = store.parts().0;
        if exit.is_some() {
            let report = if failure.is_none() {
                Transfer::Complete
            } else {
                Transfer::Failed
            };
            let out = self
                .core
                .apply(start.elapsed(), Event::Transfer(id, report));
            if out.fault.is_some() {
                failure.get_or_insert(Problem::Timeout);
            }
            let _ = self.core.apply(start.elapsed(), Event::HelperExited(id));
        } else {
            let _ = self.core.apply(start.elapsed(), Action::Cancel(id));
        }
        if let Some(Ok(file)) = staged {
            if exit == Some(0) && failure.is_none() {
                failure = models.commit(file).err().map(problem);
            } else {
                models
                    .discard_partial(model)
                    .map_err(|_| "failed staging cleanup")?;
            }
        }
        self.status.files[model as usize] = if failure.is_none() {
            Local::Verified
        } else {
            local(models, model).map_err(|_| "invalid model store")?
        };
        self.status.problem = failure;
        self.status.active = None;
        Ok(store)
    }
}

pub fn run(portal: &Portal, store: Store) -> Result<()> {
    let permitted = sandbox::network_granted()?;
    let (input, output) = io::pipe().map_err(|_| "UI input pipe")?;
    let (mut reader, writer) = io::pipe().map_err(|_| "UI output pipe")?;
    let output = cpu::writer(output, 64);
    let cancel_load = Arc::new(AtomicBool::new(false));
    let cancel = cancel_load.clone();
    let approvals = Arc::new(Approvals::new());
    let approval = approvals.clone();
    let ui = portal.spawn(Role::Ui, input, writer, io::stderr(), None)?;
    let (sender, events) = mpsc::sync_channel(8);
    let tx = sender.clone();
    std::thread::spawn(move || {
        let mut scratch = vec![0; wire::PROMPT];
        let mut last_search = 0;
        let mut last_download = None;
        loop {
            match wire::read::<Client>(&mut reader, &mut scratch) {
                Ok(Client::Search(g, serial, spec)) => {
                    if serial <= last_search {
                        approval.revoke();
                        notify(&tx, Signal::Invalid);
                        return;
                    }
                    last_search = serial;
                    approval.search.store(serial, Ordering::Release);
                    notify(&tx, Signal::Search(g, serial, spec));
                }
                Ok(Client::CancelSearch(serial)) => {
                    if serial == last_search {
                        approval.search.store(0, Ordering::Release);
                        notify(&tx, Signal::CancelSearch(serial));
                    }
                }
                Ok(Client::Models(request)) => {
                    match request {
                        Request::Download { revision, .. } => {
                            if revision == REVOKED
                                || last_download.is_some_and(|last| revision <= last)
                            {
                                approval.revoke();
                                notify(&tx, Signal::Invalid);
                                return;
                            }
                            last_download = Some(revision);
                            approval.download.store(revision, Ordering::Release);
                        }
                        Request::Cancel { revision } => {
                            approval.take_download(revision);
                        }
                        Request::Lock(true) => approval.revoke(),
                        _ => (),
                    }
                    notify(&tx, Signal::Ui(request));
                }
                Ok(Client::Background(id, hidden)) => notify(&tx, Signal::Background(id, hidden)),
                Ok(Client::Cpu(request)) => {
                    match request.command {
                        // A late shutdown racing idle expiry belongs to the
                        // old generation. Reset only on the next ordered Load.
                        Command::Load { .. } => cancel.store(false, Ordering::Release),
                        Command::Shutdown(_) => cancel.store(true, Ordering::Release),
                        _ => (),
                    }
                    notify(&tx, Signal::Cpu(request));
                }
                Err(e) => {
                    approval.revoke();
                    cancel.store(true, Ordering::Release);
                    notify(
                        &tx,
                        if e.kind() == ErrorKind::UnexpectedEof {
                            Signal::Closed
                        } else {
                            Signal::Invalid
                        },
                    );
                    return;
                }
            }
        }
    });
    let mut session = Session {
        portal,
        cancel_load,
        approvals,
        sender,
        events,
        output,
        status: Status {
            permitted,
            sizes: MODELS.map(|m| artifact(m).bytes),
            ..Status::default()
        },
        alarm: None,
        background: false,
        locked: false,
        closed: false,
        core: State::new(permitted),
    };
    session.run(store)?;
    if portal.wait(ui)? != 0 {
        return Err("isolated window failed");
    }
    Ok(())
}

#[test]
fn revoked_or_consumed_download_never_reaches_a_new_pipe() -> io::Result<()> {
    use std::io::Read;
    let approvals = Approvals::new();
    let dispatch = |revision, allowed| -> io::Result<()> {
        let (mut reader, writer) = io::pipe()?;
        let job = Download {
            model: Model::Fast,
            offset: 0,
        };
        let result = approvals.dispatch(revision, writer, job);
        if allowed {
            assert!(result.is_ok());
            assert!(matches!(
                wire::read::<Operation>(&mut reader, &mut [0; FRAME])?,
                Operation::Download(Download {
                    model: Model::Fast,
                    offset: 0
                })
            ));
        } else {
            assert!(matches!(result, Err(Problem::Cancelled)));
        }
        assert_eq!(reader.read(&mut [0])?, 0);
        Ok(())
    };
    approvals.download.store(0, Ordering::Release);
    assert!(approvals.take_download(0));
    dispatch(0, false)?;
    approvals.download.store(1, Ordering::Release);
    approvals.revoke();
    dispatch(1, false)?;
    approvals.download.store(2, Ordering::Release);
    assert!(!approvals.take_download(1));
    dispatch(2, true)?;
    dispatch(2, false)
}
