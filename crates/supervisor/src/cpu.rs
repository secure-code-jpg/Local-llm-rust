//! A single supervisor owner serializes loads and exits. Bounded pipe threads
//! keep slow readers out of cancellation and exit handling.
#[path = "search.rs"]
mod search;

use super::{Session, Signal, idle::Alarm};
use local_llm_core::{
    Action, BACKGROUND_IDLE, Command, Event, Id, Model, Worker,
    cpu::{ANSWER, Attempt, LoadError, Notice, Reply, ToWorker, send},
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
    LoadFailed(Option<u32>, LoadError),
    Closed,
    Failed,
    ReplyTimedOut,
    Invalid,
    Quit,
}

impl Session<'_> {
    pub(super) fn infer(
        &mut self,
        models: &mut Models,
        id: Id,
        model: Model,
        vulkan: bool,
    ) -> Result<()> {
        self.background = false;
        // The supervisor owns the network state machine. Bind it to this
        // verified worker independently of the UI's generation counter.
        let Some(Command::Load { generation, .. }) =
            self.core.apply(Duration::ZERO, Action::Load(model)).engine
        else {
            return Err("worker slot busy");
        };
        let result = match models.verify(model, || self.cancel_load.load(Ordering::Acquire)) {
            Ok(mut lease) => {
                let mut attempt = if vulkan {
                    Attempt::Vulkan
                } else {
                    Attempt::Cpu
                };
                loop {
                    if self.cancel_load.load(Ordering::Acquire) {
                        break End::Closed;
                    }
                    // session returns only after a matching portal exit. A lost
                    // portal propagates out and cannot authorize a replacement.
                    let end = self.session(id, &mut lease, attempt, generation)?;
                    let End::LoadFailed(planned, _) = end else {
                        break end;
                    };
                    let Some(next) = attempt.fallback(planned) else {
                        break end;
                    };
                    attempt = next;
                }
            }
            Err(_) => End::LoadFailed(None, LoadError::Verification),
        };
        let _ = self
            .core
            .apply(Duration::ZERO, Event::EngineExited(generation));
        if matches!(result, End::Invalid) {
            return Err("invalid control pipe");
        }
        if matches!(result, End::Quit) {
            self.closed = true;
            return Ok(());
        }
        let failed = match result {
            _ if self.cancel_load.load(Ordering::Acquire) => None,
            End::LoadFailed(_, reason) => Some(reason),
            End::Failed => Some(LoadError::Worker),
            End::ReplyTimedOut => Some(LoadError::ReplyTimeout),
            _ => None,
        };
        self.output
            .try_send(Notice::Exited(id, failed))
            .map_err(|_| "UI stalled")
    }

    fn session(
        &mut self,
        id: Id,
        lease: &mut Handoff<'_>,
        attempt: Attempt,
        generation: Id,
    ) -> Result<End> {
        let (input, mut sink) = io::pipe().map_err(|_| "input pipe")?;
        let (mut source, output) = io::pipe().map_err(|_| "output pipe")?;
        let Ok(fd) = lease.exposure() else {
            return Ok(End::LoadFailed(None, LoadError::Verification));
        };
        let exit_pipe = source.try_clone().map_err(|_| "exit pipe")?;
        let role = if attempt == Attempt::Cpu {
            Role::Cpu
        } else {
            Role::Gpu
        };
        let pid = self
            .portal
            .spawn(role, input, output, crate::portal::silent()?, Some(fd))?;
        let tx = self.sender.clone();
        thread::spawn(move || {
            let mut buf = vec![0; wire::CONTROL];
            while let Ok(reply) = wire::read::<Reply>(&mut source, &mut buf) {
                if tx.send(Signal::Output(id, attempt, reply)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Signal::Lost(id, attempt));
        });
        let result = if let Ok(binding) = lease.binding(id) {
            if send(&mut sink, &binding, &mut [0; 1024]).is_ok()
                && send(&mut sink, &attempt, &mut [0; 1024]).is_ok()
            {
                let context = storage::artifact(binding.model).context_tokens;
                self.drive(id, lease, writer(sink, 2), attempt, context, generation)
                    .unwrap_or(End::Failed)
            } else {
                drop(sink);
                End::LoadFailed(None, LoadError::Worker)
            }
        } else {
            drop(sink);
            End::LoadFailed(None, LoadError::Mount)
        };
        if let Err(error) = self.portal.reap_worker(pid, &exit_pipe) {
            if matches!(result, End::Quit | End::Invalid) {
                return Err(error);
            }
            // Keep the handoff and store lock until the user closes the
            // window. No replacement, file operation or transfer is safe.
            self.output
                .try_send(Notice::ExitUnconfirmed(id))
                .map_err(|_| "UI stalled")?;
            loop {
                match self.events.recv() {
                    Ok(Signal::Closed) => return Ok(End::Quit),
                    Ok(Signal::Invalid) | Err(_) => return Err(error),
                    _ => (),
                }
            }
        }
        if let Some(alarm) = &mut self.alarm {
            alarm.cancel()?;
        }
        Ok(result)
    }

    fn idle(&mut self, ready: bool) -> Result<()> {
        if ready && self.background {
            let alarm = match &mut self.alarm {
                Some(alarm) => alarm,
                slot => slot.insert(Alarm::new(self.sender.clone())?),
            };
            alarm.arm(BACKGROUND_IDLE)?;
        } else if let Some(alarm) = &mut self.alarm {
            alarm.cancel()?;
        }
        Ok(())
    }

    fn drive(
        &mut self,
        id: Id,
        lease: &mut Handoff<'_>,
        worker: SyncSender<ToWorker>,
        attempt: Attempt,
        context: u32,
        policy_id: Id,
    ) -> Result<End> {
        let mut ready = false;
        let mut planned = None;
        let mut active = None;
        let mut last_turn = id;
        let mut trimmed = false;
        let mut remaining = ANSWER;
        let mut deadline = Some(Instant::now() + Duration::from_secs(180));
        let mut stopping = false;
        loop {
            let lost = |reason| {
                if !ready {
                    End::LoadFailed(planned, reason)
                } else if !stopping && reason == LoadError::Timeout {
                    End::ReplyTimedOut
                } else {
                    End::Failed
                }
            };
            let event = if let Some(at) = deadline {
                let Some(left) = at.checked_duration_since(Instant::now()) else {
                    return Ok(lost(LoadError::Timeout));
                };
                match self.events.recv_timeout(left) {
                    Ok(event) => event,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Err("disconnected"),
                    Err(mpsc::RecvTimeoutError::Timeout) => return Ok(lost(LoadError::Timeout)),
                }
            } else {
                self.events.recv().map_err(|_| "disconnected")?
            };
            // Check before accepting a refocus, including immediately after
            // resume. Never interrupt a load, reply or pending Stop.
            if ready
                && active.is_none()
                && self.background
                && self.alarm.as_ref().is_some_and(Alarm::expired)
                && !matches!(event, Signal::Closed | Signal::Invalid | Signal::Ui(_))
            {
                self.output
                    .try_send(Notice::IdleExpired(id))
                    .map_err(|_| "UI stalled")?;
                return Ok(End::Closed);
            }
            match event {
                Signal::Background(g, hidden) if g == id => {
                    self.background = hidden;
                    self.idle(ready && active.is_none())?;
                }
                Signal::Closed => return Ok(End::Quit),
                Signal::Lost(g, a) if (g, a) == (id, attempt) => {
                    return Ok(lost(LoadError::Worker));
                }
                Signal::Ui(Request::Lock(locked)) => self.lock(locked),
                Signal::Invalid => return Ok(End::Invalid),
                Signal::Search(g, serial, spec) if g == id && ready && active.is_none() => {
                    self.idle(false)?;
                    let Ok(result) = self.search(id, attempt, serial, spec) else {
                        return Ok(End::Invalid);
                    };
                    if let Some(end) = result {
                        return Ok(end);
                    }
                    self.idle(true)?;
                }
                Signal::Cpu(request) => {
                    match request.command {
                        Command::Shutdown(g) if g == id => return Ok(End::Closed),
                        Command::Run {
                            generation, turn, ..
                        } if generation == id && ready && active.is_none() && turn > last_turn => {
                            self.idle(false)?;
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
                Signal::Output(g, a, report) if (g, a) == (id, attempt) => {
                    match &report {
                        Reply::LoadFailed(reason) if !ready => {
                            return Ok(End::LoadFailed(planned, *reason));
                        }
                        Reply::Planned(n)
                            if !ready
                                && planned.is_none()
                                && *n <= attempt.limit()
                                && (*n == 0) == (attempt == Attempt::Cpu) =>
                        {
                            planned = Some(*n);
                            continue;
                        }
                        Reply::Ready(p)
                            if !ready && planned == Some(p.gpu_layers) && context == p.context =>
                        {
                            lease.exposure().map_err(|_| "model changed")?;
                            let status = self
                                .core
                                .apply(Duration::ZERO, Event::Worker(policy_id, Worker::Ready));
                            if status.fault.is_some() {
                                return Err("invalid worker state");
                            }
                            ready = true;
                            deadline = None;
                            self.idle(true)?;
                        }
                        Reply::Text(turn, text) if active == Some(*turn) => {
                            remaining = remaining.checked_sub(text.len()).ok_or("output limit")?;
                            if stopping {
                                continue;
                            }
                        }
                        Reply::Trimmed(turn) if active == Some(*turn) && !trimmed => trimmed = true,
                        Reply::Done(turn, _, _) if active == Some(*turn) => {
                            active = None;
                            stopping = false;
                            deadline = None;
                            self.idle(true)?;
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
