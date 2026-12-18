//! A single supervisor owner serializes loads and exits. Bounded pipe threads
//! keep slow readers out of cancellation and exit handling.
use super::Portal;
use local_llm_core::{
    Command, Id, Model,
    cpu::{ANSWER, Notice, Reply, Request, ToWorker, send},
    wire,
};
use sandbox::{Result, Role};
use std::{
    io::{self, PipeReader, PipeWriter},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use storage::{Handoff, Models};

enum Event {
    Ui(Request),
    Output(Id, Reply),
    Lost(Id),
    Quit,
}

struct Broker {
    tx: SyncSender<Event>,
    rx: Receiver<Event>,
    ui: SyncSender<Notice>,
    cancel: Arc<AtomicBool>,
}

fn writer<T: wire::Message + Send + 'static>(mut pipe: PipeWriter, limit: usize) -> SyncSender<T> {
    let (tx, rx) = mpsc::sync_channel(limit);
    thread::spawn(move || {
        let mut buf = vec![0; T::MAX + 4];
        for msg in rx {
            if send(&mut pipe, &msg, &mut buf).is_err() {
                break;
            }
        }
    });
    tx
}

pub fn serve(
    portal: &Portal,
    models: &mut Models,
    mut from_ui: PipeReader,
    to_ui: PipeWriter,
) -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(8);
    let cancel = Arc::new(AtomicBool::new(false));
    let broker = Broker {
        tx: tx.clone(),
        rx,
        ui: writer(to_ui, 64),
        cancel: cancel.clone(),
    };
    let inventory = [Model::Fast, Model::Search, Model::Medium, Model::Large]
        .map(|id| models.present(id).unwrap_or(false));
    broker
        .ui
        .send(Notice::Inventory(inventory))
        .map_err(|_| "inventory")?;
    thread::spawn(move || {
        let mut buf = vec![0; wire::PROMPT];
        while let Ok(req) = wire::read::<Request>(&mut from_ui, &mut buf) {
            if matches!(req.command, Command::Shutdown(_)) {
                cancel.store(true, Ordering::Release);
            }
            if tx.send(Event::Ui(req)).is_err() {
                return;
            }
        }
        cancel.store(true, Ordering::Release);
        let _ = tx.send(Event::Quit);
    });
    let mut last = None;
    loop {
        let (id, model) = match broker.rx.recv().map_err(|_| "UI gone")? {
            Event::Ui(Request {
                command: Command::Load { generation, model },
                ..
            }) if last.is_none_or(|prior| generation > prior) => (generation, model),
            Event::Quit => return Ok(()),
            Event::Ui(Request {
                command: Command::Run { generation, .. },
                ..
            }) if last == Some(generation) => continue,
            // A closing pipe may still have queued output or Stop in flight.
            Event::Output(..)
            | Event::Lost(_)
            | Event::Ui(Request {
                command: Command::Shutdown(_) | Command::Stop { .. },
                ..
            }) => continue,
            _ => return Err("expected load"),
        };
        last = Some(id);
        let lease = models.verify(model, || broker.cancel.load(Ordering::Acquire));
        let result = match lease {
            Ok(mut lease) => broker.session(portal, id, &mut lease)?,
            Err(_) => End::Failed,
        };
        if matches!(result, End::Quit) {
            return Ok(());
        }
        let failed = matches!(result, End::Failed) && !broker.cancel.load(Ordering::Acquire);
        broker.cancel.store(false, Ordering::Release);
        broker
            .ui
            .try_send(Notice::Exited(id, failed))
            .map_err(|_| "UI stalled")?;
    }
}

enum End {
    Closed,
    Failed,
    Quit,
}

impl Broker {
    fn session(&self, portal: &Portal, id: Id, lease: &mut Handoff<'_>) -> Result<End> {
        let (input, mut sink) = io::pipe().map_err(|_| "input pipe")?;
        let (mut source, output) = io::pipe().map_err(|_| "output pipe")?;
        let Ok(fd) = lease.exposure() else {
            return Ok(End::Failed);
        };
        let pid = portal.spawn(Role::Cpu, input, output, Some(fd))?;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut buf = vec![0; wire::CONTROL];
            while let Ok(reply) = wire::read::<Reply>(&mut source, &mut buf) {
                if tx.send(Event::Output(id, reply)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Event::Lost(id));
        });
        let result = if let Ok(binding) = lease.binding(id)
            && send(&mut sink, &binding, &mut [0; 1024]).is_ok()
        {
            self.drive(id, lease, writer(sink, 2))
                .unwrap_or(End::Failed)
        } else {
            drop(sink);
            End::Failed
        };
        portal.reap_cpu(pid)?;
        Ok(result)
    }

    fn drive(&self, id: Id, lease: &mut Handoff<'_>, worker: SyncSender<ToWorker>) -> Result<End> {
        let mut ready = false;
        let mut active = None;
        let mut last_turn = id;
        let mut trimmed = false;
        let mut remaining = ANSWER;
        let mut deadline = Some(Instant::now() + Duration::from_secs(180));
        let mut stopping = false;
        loop {
            let event = if let Some(at) = deadline {
                let left = at
                    .checked_duration_since(Instant::now())
                    .ok_or("worker timeout")?;
                self.rx.recv_timeout(left).map_err(|_| "worker timeout")?
            } else {
                self.rx.recv().map_err(|_| "disconnected")?
            };
            match event {
                Event::Quit => return Ok(End::Quit),
                Event::Lost(g) if g == id => return Ok(End::Failed),
                Event::Ui(request) => {
                    match request.command {
                        Command::Shutdown(g) if g == id => return Ok(End::Closed),
                        Command::Run {
                            generation, turn, ..
                        } if generation == id && ready && active.is_none() && turn > last_turn => {
                            last_turn = turn;
                            trimmed = false;
                            active = Some(turn);
                            remaining = ANSWER;
                            deadline = Some(Instant::now() + Duration::from_secs(600));
                        }
                        Command::Stop { generation, turn }
                            if generation == id && active == Some(turn) && !stopping =>
                        {
                            stopping = true;
                            deadline = Some(Instant::now() + Duration::from_secs(2));
                        }
                        Command::Stop { .. } => continue,
                        _ => return Err("unexpected UI command"),
                    }
                    worker
                        .try_send(ToWorker(request))
                        .map_err(|_| "worker unavailable")?;
                }
                Event::Output(g, report) if g == id => {
                    match &report {
                        Reply::Ready if !ready => {
                            lease.exposure().map_err(|_| "model changed")?;
                            ready = true;
                            deadline = None;
                        }
                        Reply::Text(turn, text) if active == Some(*turn) => {
                            remaining = remaining.checked_sub(text.len()).ok_or("output limit")?;
                            if stopping {
                                continue;
                            }
                        }
                        Reply::Trimmed(turn) if active == Some(*turn) && !trimmed => trimmed = true,
                        Reply::Done(turn, _) if active == Some(*turn) => {
                            active = None;
                            stopping = false;
                            deadline = None;
                        }
                        _ => return Err("invalid worker response"),
                    }
                    self.ui
                        .try_send(Notice::Worker(id, report))
                        .map_err(|_| "UI stalled")?;
                }
                _ => (),
            }
        }
    }
}
