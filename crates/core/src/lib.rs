#![forbid(unsafe_code)]

//! Deterministic supervisor decisions. Only the adapter owns clocks, pipes and processes.
pub mod cpu;
pub mod downloads;
mod network;
pub mod search;
pub mod wire;

use serde::{Deserialize, Serialize};
use std::{borrow::Cow, time::Duration};

use network::Network;
pub use network::{Job, NetworkCommand, Review, Transfer};

pub const BACKGROUND_IDLE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    Fast,
    Search,
    Medium,
    Large,
}

/// Session-local identities are allocated by the supervisor, never by children.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, PartialOrd, Ord)]
pub struct Id(u64);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Background,
    Foreground,
    Load(Model),
    Send { model: Model, prompt: String },
    Stop,
    Unload,
    Delete(Model),
    LockOffline(bool),
    Approve(Id),
    Cancel(Id),
    Quit,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub enum Worker<'a> {
    Ready,
    Token {
        turn: Id,
        #[serde(borrow)]
        text: Cow<'a, str>,
    },
    Finished {
        turn: Id,
    },
    Failed,
}

/// Bind every report to the actual pipe. Only a trusted process observer can
/// report an exit, including definitive failure to create the process.
pub enum Event<'a> {
    User(Action),
    Worker(Id, Worker<'a>),
    Transfer(Id, Transfer),
    EngineExited(Id),
    HelperExited(Id),
    Timer(Timer),
}

impl From<Action> for Event<'_> {
    fn from(action: Action) -> Self {
        Self::User(action)
    }
}

impl From<Timer> for Event<'_> {
    fn from(timer: Timer) -> Self {
        Self::Timer(timer)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timer {
    pub at: Duration,
    owner: Id,
    serial: Id,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Load {
        generation: Id,
        model: Model,
    },
    Run {
        generation: Id,
        turn: Id,
        prompt: String,
    },
    Stop {
        generation: Id,
        turn: Id,
    },
    Shutdown(Id),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Busy,
    Invalid,
    WorkerLost,
    TransferFailed,
    Expired,
    Exhausted,
}

/// At most one effect of each kind. Deliver before processing the next event.
#[must_use]
#[derive(Default, Debug, PartialEq)]
pub struct Effects<'a> {
    pub engine: Option<Command>,
    pub network: Option<NetworkCommand>,
    pub delete: Option<Model>,
    pub token: Option<Cow<'a, str>>,
    pub fault: Option<Fault>,
}

struct Request {
    model: Model,
    prompt: Option<String>,
}

enum Phase {
    Loading(Option<String>),
    Idle,
    Running(Id),
    Cancelling(Id),
    Closing(Option<Request>),
}

struct Engine {
    id: Id,
    model: Model,
    phase: Phase,
}

#[derive(Default)]
pub struct State {
    serial: u64,
    background: bool,
    idle: Option<Timer>,
    engine: Option<Engine>,
    network: Network,
    deleting: Option<Model>,
    quitting: bool,
}

impl State {
    /// Supply only the verified effective Flatpak grant. Unknown means false.
    pub fn new(network_permitted: bool) -> Self {
        Self {
            network: Network::new(network_permitted),
            ..Self::default()
        }
    }

    pub fn idle_timer(&self) -> Option<Timer> {
        self.idle
    }

    pub fn transfer_timer(&self) -> Option<Timer> {
        self.network.timer()
    }

    pub fn closed(&self) -> bool {
        self.quitting && self.engine.is_none() && !self.network.busy()
    }

    /// Stage a supervisor-validated immutable snapshot for display. Editing
    /// replaces the previous review. Only a subsequent UI approval can start it.
    pub fn review(&mut self, review: Review) -> Result<Id, Fault> {
        self.network.discard_review();
        if self.quitting || self.deleting.is_some() || !review.valid() {
            return Err(Fault::Invalid);
        }
        if review.is_search() && !self.lucy_idle() {
            return Err(Fault::Busy);
        }
        let id = self.next_id()?;
        self.network.review(id, review)?;
        Ok(id)
    }

    fn lucy_idle(&self) -> bool {
        matches!(
            self.engine,
            Some(Engine {
                model: Model::Search,
                phase: Phase::Idle,
                ..
            })
        )
    }

    fn next_id(&mut self) -> Result<Id, Fault> {
        self.serial = self.serial.checked_add(1).ok_or(Fault::Exhausted)?;
        Ok(Id(self.serial))
    }

    /// `now` is elapsed monotonic time sampled by the owner, never a child timestamp.
    pub fn apply<'a>(&mut self, now: Duration, event: impl Into<Event<'a>>) -> Effects<'a> {
        let mut out = Effects::default();
        if let Err(fault) = self.transition(now, event.into(), &mut out) {
            out.fault = Some(fault);
        }
        if let Some(model) = self.deleting
            && self.engine.as_ref().is_none_or(|e| e.model != model)
            && !self.network.downloading(model)
        {
            out.delete = self.deleting.take();
        }
        self.update_idle(now, &mut out);
        out
    }

    fn update_idle(&mut self, now: Duration, out: &mut Effects<'_>) {
        let Some(Engine {
            id,
            phase: Phase::Idle,
            ..
        }) = self.engine
        else {
            self.idle = None;
            return;
        };
        if !self.background || self.network.searching() {
            self.idle = None;
        } else if self.idle.is_none() {
            if let (Some(at), Ok(serial)) = (now.checked_add(BACKGROUND_IDLE), self.next_id()) {
                self.idle = Some(Timer {
                    owner: id,
                    serial,
                    at,
                });
            } else {
                out.fault = Some(Fault::Exhausted);
                self.shutdown(None, out);
            }
        }
    }

    fn transition<'a>(
        &mut self,
        now: Duration,
        event: Event<'a>,
        out: &mut Effects<'a>,
    ) -> Result<(), Fault> {
        match event {
            Event::User(_) if self.quitting => (),
            Event::User(action) => match action {
                Action::Background => self.background = true,
                Action::Foreground => self.background = false,
                Action::Load(model) => self.request(
                    Request {
                        model,
                        prompt: None,
                    },
                    out,
                )?,
                Action::Send { model, prompt } => {
                    if prompt.is_empty() || prompt.len() > wire::PROMPT {
                        return Err(Fault::Invalid);
                    }
                    self.request(
                        Request {
                            model,
                            prompt: Some(prompt),
                        },
                        out,
                    )?;
                }
                Action::Stop => {
                    self.network.cancel_search(out);
                    if let Some(engine) = &mut self.engine {
                        match engine.phase {
                            Phase::Running(turn) => {
                                engine.phase = Phase::Cancelling(turn);
                                out.engine = Some(Command::Stop {
                                    generation: engine.id,
                                    turn,
                                });
                            }
                            Phase::Loading(_) | Phase::Closing(_) => self.shutdown(None, out),
                            _ => (),
                        }
                    }
                }
                Action::Unload => self.shutdown(None, out),
                Action::Delete(model) => {
                    if self.deleting.is_some() {
                        return Err(Fault::Busy);
                    }
                    self.deleting = Some(model);
                    self.network.delete(model, out);
                    if let Some(engine) = &mut self.engine {
                        if engine.model == model {
                            self.shutdown(None, out);
                        } else if let Phase::Closing(next) = &mut engine.phase {
                            next.take_if(|request| request.model == model);
                        }
                    }
                }
                Action::LockOffline(lock) => self.network.lock(lock, out),
                Action::Approve(id) => self.network.approve(id, now, out)?,
                Action::Cancel(id) => self.network.cancel(id, out),
                Action::Quit => {
                    self.quitting = true;
                    self.network.lock(true, out);
                    self.shutdown(None, out);
                }
            },
            Event::Worker(id, report) => self.worker(id, report, out)?,
            Event::EngineExited(id) => {
                if let Some(engine) = self.engine.take_if(|engine| engine.id == id) {
                    self.network.cancel_search(out);
                    match engine.phase {
                        Phase::Closing(Some(next)) => self.request(next, out)?,
                        Phase::Closing(None) => (),
                        _ => return Err(Fault::WorkerLost),
                    }
                }
            }
            Event::Transfer(id, report) => self.network.report(id, report, now, out),
            Event::HelperExited(id) => self.network.exited(id, out),
            Event::Timer(timer) if now >= timer.at => {
                if self.idle == Some(timer) {
                    self.shutdown(None, out);
                } else if self.transfer_timer() == Some(timer) {
                    self.network.cancel(timer.owner, out);
                    out.fault = Some(Fault::Expired);
                }
            }
            Event::Timer(_) => (),
        }
        Ok(())
    }

    fn request(&mut self, request: Request, out: &mut Effects<'_>) -> Result<(), Fault> {
        if self.deleting == Some(request.model) {
            return Err(Fault::Busy);
        }
        let Some(engine) = &self.engine else {
            let id = self.next_id()?;
            self.engine = Some(Engine {
                id,
                model: request.model,
                phase: Phase::Loading(request.prompt),
            });
            out.engine = Some(Command::Load {
                generation: id,
                model: request.model,
            });
            return Ok(());
        };
        if engine.model != request.model || matches!(engine.phase, Phase::Closing(_)) {
            self.shutdown(Some(request), out);
        } else if !matches!(engine.phase, Phase::Idle) || self.network.searching() {
            return Err(Fault::Busy);
        } else {
            self.idle = None;
            if let Some(prompt) = request.prompt {
                self.network.cancel_search(out);
                self.run(prompt, out)?;
            }
        }
        Ok(())
    }

    fn run(&mut self, prompt: String, out: &mut Effects<'_>) -> Result<(), Fault> {
        let turn = self.next_id()?;
        let engine = self.engine.as_mut().ok_or(Fault::Invalid)?;
        engine.phase = Phase::Running(turn);
        out.engine = Some(Command::Run {
            generation: engine.id,
            turn,
            prompt,
        });
        Ok(())
    }

    fn shutdown(&mut self, next: Option<Request>, out: &mut Effects<'_>) {
        self.network.cancel_search(out);
        if let Some(engine) = &mut self.engine {
            if !matches!(engine.phase, Phase::Closing(_)) {
                out.engine = Some(Command::Shutdown(engine.id));
            }
            engine.phase = Phase::Closing(next);
        }
    }

    fn worker<'a>(
        &mut self,
        id: Id,
        report: Worker<'a>,
        out: &mut Effects<'a>,
    ) -> Result<(), Fault> {
        let Some(engine) = self.engine.as_mut().filter(|e| e.id == id) else {
            return Ok(());
        };
        match (&mut engine.phase, report) {
            (Phase::Closing(_), _) => (),
            (Phase::Loading(pending), Worker::Ready) => {
                let prompt = pending.take();
                engine.phase = Phase::Idle;
                if let Some(prompt) = prompt {
                    self.run(prompt, out)?;
                }
            }
            (Phase::Running(active), Worker::Token { turn, text }) if *active == turn => {
                if text.len() > wire::TOKEN {
                    self.shutdown(None, out);
                    return Err(Fault::Invalid);
                }
                out.token = Some(text);
            }
            (Phase::Running(active) | Phase::Cancelling(active), Worker::Finished { turn })
                if *active == turn =>
            {
                engine.phase = Phase::Idle;
            }
            (_, Worker::Token { .. } | Worker::Finished { .. }) => (),
            (_, Worker::Failed | Worker::Ready) => {
                self.shutdown(None, out);
                return Err(Fault::WorkerLost);
            }
        }
        Ok(())
    }
}
