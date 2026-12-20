//! A single supervisor owner serializes loads and exits. Bounded pipe threads
//! keep slow readers out of cancellation and exit handling.
use super::{Session, Signal};
use local_llm_core::{
    Command, Id, Model,
    cpu::{ANSWER, Notice, Reply, ToWorker, send},
    downloads::Request,
    wire,
};
use sandbox::{Result, Role};
use std::{
    io::{self, PipeWriter},
    sync::{
        atomic::Ordering,
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use storage::{Handoff, Models};

pub(super) fn writer<T: wire::Message + Send + 'static>(
    mut pipe: PipeWriter,
    limit: usize,
) -> SyncSender<T> {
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

enum End {
    Closed,
    Failed,
    Invalid,
    Quit,
}

impl Session<'_> {
    pub(super) fn infer(&mut self, models: &mut Models, id: Id, model: Model) -> Result<()> {
        let result = match models.verify(model, || self.cancel_load.load(Ordering::Acquire)) {
            Ok(mut lease) => self.session(id, &mut lease)?,
            Err(_) => End::Failed,
        };
        if matches!(result, End::Invalid) {
            return Err("invalid control pipe");
        }
        if matches!(result, End::Quit) {
            self.closed = true;
            return Ok(());
        }
        let failed = matches!(result, End::Failed) && !self.cancel_load.load(Ordering::Acquire);
        self.cancel_load.store(false, Ordering::Release);
        self.output
            .try_send(Notice::Exited(id, failed))
            .map_err(|_| "UI stalled")
    }

    fn session(&mut self, id: Id, lease: &mut Handoff<'_>) -> Result<End> {
        let (input, mut sink) = io::pipe().map_err(|_| "input pipe")?;
        let (mut source, output) = io::pipe().map_err(|_| "output pipe")?;
        let Ok(fd) = lease.exposure() else {
            return Ok(End::Failed);
        };
        let pid = self
            .portal
            .spawn(Role::Cpu, input, output, io::stderr(), Some(fd))?;
        let tx = self.sender.clone();
        thread::spawn(move || {
            let mut buf = vec![0; wire::CONTROL];
            while let Ok(reply) = wire::read::<Reply>(&mut source, &mut buf) {
                if tx.send(Signal::Output(id, reply)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Signal::Lost(id));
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
        self.portal.reap_cpu(pid)?;
        Ok(result)
    }

    fn drive(
        &mut self,
        id: Id,
        lease: &mut Handoff<'_>,
        worker: SyncSender<ToWorker>,
    ) -> Result<End> {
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
                self.events
                    .recv_timeout(left)
                    .map_err(|_| "worker timeout")?
            } else {
                self.events.recv().map_err(|_| "disconnected")?
            };
            match event {
                Signal::Closed => return Ok(End::Quit),
                Signal::Lost(g) if g == id => return Ok(End::Failed),
                Signal::Ui(Request::Lock(locked)) => self.lock(locked),
                Signal::Invalid => return Ok(End::Invalid),
                Signal::Cpu(request) => {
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
                Signal::Output(g, report) if g == id => {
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
                    self.output
                        .try_send(Notice::Worker(id, report))
                        .map_err(|_| "UI stalled")?;
                }
                _ => (),
            }
        }
    }
}
