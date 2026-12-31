//! Only the offline UI owns visible chat. No model handles cross these pipes.
#[path = "reveal.rs"]
mod reveal;
#[path = "search.rs"]
pub mod search;
use crate::downloads::Downloads;
use eframe::egui;
use local_llm_core::{
    Action, Command, Event, Id, Model, State, Worker,
    cpu::{Client, Finish, LoadError, Notice, Placement, QUESTION, Reply, Request, send},
    downloads::{MODELS, Status},
    wire,
};
use std::{
    borrow::Cow,
    io,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

pub const MAX_TURNS: usize = 32;

// Format once on completion, never while painting or building model history.
fn performance(t: local_llm_core::cpu::Timing) -> String {
    use std::fmt::Write;
    let mut line = format!("Model · {:.2} s to first token", t.first_us as f64 / 1e6);
    if t.generated > 1 && t.decode_us > 0 {
        let speed = f64::from(t.generated - 1) * 1e6 / t.decode_us as f64;
        let _ = write!(line, " · {speed:.1} tokens/s");
    }
    if t.reused > 0 {
        let _ = write!(line, " · {}/{} prompt tokens reused", t.reused, t.input);
    }
    line
}

fn load_message(reason: LoadError) -> Cow<'static, str> {
    match reason {
        LoadError::Memory { required, budget } => {
            return format!(
                "Model needs {:.2} GiB. Usable budget is {:.2} GiB after system reserves and memory limits. Close other apps or try a smaller model.",
                required as f64 / 1073741824.0, budget as f64 / 1073741824.0,
            ).into();
        }
        LoadError::Verification => "Model file failed verification. Check storage or download it again.",
        LoadError::Mount => "The worker could not open the verified read-only model.",
        LoadError::Cpu => "This CPU lacks a required instruction set (AVX2, FMA, F16C or BMI2).",
        LoadError::Device => "Intel Vulkan initialization failed. Try CPU.",
        LoadError::Counters => "Cannot read system memory limits. Loading stopped for safety.",
        LoadError::Model => "The inference engine could not open the verified GGUF model.",
        LoadError::Context => "The engine could not create the model context or verify placement.",
        LoadError::Allocation => "The engine could not allocate the token batch.",
        LoadError::Timeout => "The model did not finish loading within 3 minutes.",
        LoadError::ReplyTimeout => "The reply exceeded 10 minutes. Try a shorter request or a smaller model.",
        LoadError::Worker => "The inference worker exited unexpectedly. Check system memory and retry.",
    }.into()
}

pub struct Cpu {
    tx: mpsc::SyncSender<Client>,
    pub web: search::Web,
    generation: Option<Id>,
    loading: Option<usize>,
    turn: Option<Id>,
    stopping: bool,
    closing: bool,
    pub blocked: bool,
    complete: [bool; MAX_TURNS],
    pub vulkan: bool,
    pub requested_vulkan: bool,
    pub placement: Option<Placement>,
}

impl Cpu {
    pub fn background(&self, hidden: bool) {
        if let Some(id) = self.generation
            && !self.closing
            && self.tx.try_send(Client::Background(id, hidden)).is_err()
        {
            std::process::exit(1);
        }
    }

    pub fn awaiting_load(&self) -> bool {
        self.turn.is_none() && (self.loading.is_some() || self.closing)
    }

    pub fn status(&self) -> Option<&'static str> {
        if self.blocked {
            Some("Worker exit unconfirmed")
        } else if self.closing {
            Some("Unloading…")
        } else if self.stopping {
            Some("Stopping…")
        } else if self.web.pending.is_some() {
            Some("Searching and reading pages…")
        } else if self.loading.is_some() {
            Some("Checking and loading…")
        } else if self.web.plan.is_some() {
            Some("Lucy is choosing search terms…")
        } else if self.web.answer.is_some() {
            Some("Lucy is answering from sources…")
        } else if self.turn.is_some() {
            Some("Streaming")
        } else {
            None
        }
    }

    pub fn dispatch(
        &mut self,
        command: Command,
        turns: &[(String, String)],
        note: &mut Cow<'static, str>,
    ) {
        let mut history = Vec::new();
        match &command {
            Command::Load { generation, model } => {
                *note = "".into();
                self.generation = Some(*generation);
                self.requested_vulkan = self.vulkan;
                self.loading = Some(*model as usize);
            }
            Command::Run { turn, .. } => {
                self.turn = Some(*turn);
                *note = "".into();
                // Even worst-case JSON escaping must fit one prompt frame.
                let mut left = local_llm_core::cpu::HISTORY;
                if self.web.answer.is_none() && self.web.plan.is_none() {
                    for (i, pair) in turns.iter().enumerate().rev().skip(1) {
                        if !self.complete[i] {
                            continue;
                        }
                        let size = pair.0.len() + pair.1.len();
                        if size > left {
                            *note = "Older turns were left out of this response.".into();
                            break;
                        }
                        left -= size;
                        history.push(pair.clone());
                    }
                    history.reverse();
                }
            }
            Command::Stop { .. } => self.stopping = true,
            Command::Shutdown(_) if self.closing => return,
            Command::Shutdown(_) => self.closing = true,
        }
        let query = self.web.plan.is_some() && matches!(command, Command::Run { .. });
        let vulkan = self.vulkan && matches!(command, Command::Load { .. });
        if self
            .tx
            .try_send(Client::Cpu(Request {
                command,
                history,
                vulkan,
                query,
            }))
            .is_err()
        {
            // Losing the control channel must also end the portal session.
            std::process::exit(1);
        }
    }
}

pub struct Session {
    pub cpu: Cpu,
    pub npu: bool,
    pub downloads: Downloads,
    pub selected: usize,
    pub note: Cow<'static, str>,
    core: State,
    pub loaded: Option<usize>,
    pub turns: Vec<(String, String)>,
    pub performance: [Option<String>; MAX_TURNS],
    background: bool,
    hidden: bool,
    chat_visible: bool,
    reveal: Option<reveal::Reveal>,
    pub closed: bool,
    pub unloaded: bool,
}

impl Session {
    pub fn new(tx: mpsc::SyncSender<Client>, status: Status) -> Self {
        let mut session = Self {
            npu: false,
            downloads: Downloads::new(tx.clone()),
            selected: Model::Medium as usize,
            cpu: Cpu {
                tx,
                vulkan: true,
                requested_vulkan: true,
                placement: None,
                web: search::Web::default(),
                generation: None,
                loading: None,
                turn: None,
                stopping: false,
                closing: false,
                blocked: false,
                complete: [false; MAX_TURNS],
            },
            note: "".into(),
            core: State::new(false),
            loaded: None,
            turns: Vec::new(),
            performance: Default::default(),
            background: false,
            hidden: false,
            chat_visible: true,
            reveal: None,
            closed: false,
            unloaded: false,
        };
        session.refresh(status);
        session
    }

    pub fn refresh(&mut self, status: Status) {
        self.downloads.refresh(status);
        if !self.downloads.installed(self.selected)
            && let Some(i) = (0..MODELS.len())
                .find(|&i| MODELS[i] != Model::Search && self.downloads.installed(i))
        {
            self.selected = i;
        }
    }

    pub fn busy(&self) -> bool {
        self.cpu.status().is_some()
    }

    pub fn status(&self) -> &'static str {
        if self.npu && self.cpu.blocked {
            return "NPU disconnected";
        }
        self.cpu.status().unwrap_or(if self.loaded.is_some() {
            "Ready"
        } else if self.unloaded {
            "Unloaded after 2 minutes"
        } else {
            "No model loaded"
        })
    }

    pub fn focus(&mut self, foreground: bool) {
        if self.background == foreground {
            self.background = !foreground;
            self.cpu.background(self.background);
        }
    }

    // Keyboard focus drives idle eviction. A visible tiled window can
    // still show a live answer while the keyboard is in another window.
    pub fn view(&mut self, hidden: bool, chat: bool) {
        self.hidden = hidden;
        self.chat_visible = chat && !hidden;
        if !self.chat_visible {
            self.reveal = None;
        }
    }

    pub fn frame(&mut self, now: Duration) -> Option<(usize, Duration)> {
        let reveal = self.reveal.as_mut()?;
        let (_, text) = self.turns.last()?;
        let cited = self.cpu.web.sources_for(self.turns.len() - 1).is_some();
        let (shown, delay) = reveal.advance(text, cited, now);
        if delay.is_none() {
            self.reveal = None;
        }
        delay.map(|wait| (shown, wait))
    }

    pub fn can_send(&self, draft: &str) -> bool {
        !self.busy()
            && !self.downloads.busy()
            && self.downloads.installed(self.selected)
            && self.turns.len() < MAX_TURNS
            && draft.len() <= QUESTION
            && !draft.trim().is_empty()
    }

    pub fn send(&mut self, draft: &mut String, now: Duration) -> bool {
        if !self.can_send(draft) {
            return false;
        }
        self.reveal = None;
        let prompt = std::mem::take(draft);
        self.turns.push((prompt.clone(), String::new()));
        self.apply(
            Action::Send {
                model: MODELS[self.selected],
                prompt,
            },
            now,
        );
        true
    }

    /// Apply the preference only after the current worker has exited.
    pub fn reload(&mut self, now: Duration) {
        if let Some(index) = self.loaded
            && !self.busy()
            && !self.downloads.busy()
        {
            self.apply(Action::Unload, now);
            self.apply(Action::Load(MODELS[index]), now);
        }
    }

    pub fn stop(&mut self, now: Duration) {
        self.reveal = None;
        if self.cpu.web.pending.is_some() {
            self.cpu.cancel_search();
        } else if self.busy() && !self.cpu.blocked {
            if self.cpu.awaiting_load() && self.cpu.web.plan.is_some() {
                self.cpu.web.abandon();
            } else if self.cpu.awaiting_load()
                && let Some((_, answer)) = self.turns.last_mut()
                && answer.is_empty()
            {
                answer.push_str(" [Stopped]");
            }
            self.apply(Action::Stop, now);
        }
    }

    pub fn apply<'a>(&mut self, event: impl Into<Event<'a>>, now: Duration) {
        let out = self.core.apply(now, event);
        if let Some(text) = out.token {
            if let Some(plan) = self.cpu.web.plan.as_mut() {
                if plan.proposal.len() <= local_llm_core::research::QUESTION {
                    plan.proposal.push_str(&text);
                }
            } else if let Some((_, answer)) = self.turns.last_mut() {
                let before = answer.len();
                if text.len() > local_llm_core::cpu::ANSWER.saturating_sub(before) {
                    std::process::exit(1);
                }
                if let Some(filter) = self.cpu.web.answer.as_mut() {
                    filter.push(&text, answer);
                } else {
                    answer.push_str(&text);
                }
                if answer.len() > before
                    && self.chat_visible
                    && self.reveal.is_none()
                    && !self.cpu.stopping
                {
                    self.reveal = Some(reveal::Reveal::new(before, now));
                }
            }
        }
        if let Some(cmd) = out.engine {
            let loading = matches!(cmd, Command::Load { .. });
            self.cpu.dispatch(cmd, &self.turns, &mut self.note);
            if loading {
                self.unloaded = false;
                if self.background {
                    self.cpu.background(true);
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.turns.clear();
        self.reveal = None;
        self.performance.fill(None);
        self.note = "".into();
        self.cpu.complete.fill(false);
        self.cpu.web.sources.clear();
        self.cpu.web.answer = None;
    }

    fn notice(&mut self, msg: Notice, now: Duration) {
        let cpu = &mut self.cpu;
        let event = match msg {
            Notice::Search(serial, outcome) => {
                self.searched(serial, outcome, now);
                return;
            }
            Notice::Worker(g, report) if cpu.generation == Some(g) && !cpu.closing => {
                let worker = match report {
                    Reply::Ready(placement) => {
                        cpu.placement = Some(placement);
                        self.loaded = cpu.loading.take();
                        Worker::Ready
                    }
                    Reply::Text(turn, text) if cpu.turn == Some(turn) => Worker::Token {
                        turn,
                        text: text.into(),
                    },
                    Reply::Trimmed(turn) if cpu.turn == Some(turn) => {
                        self.note = "Older turns were left out of this response.".into();
                        return;
                    }
                    Reply::Done(turn, reason, timing) if cpu.turn == Some(turn) => {
                        cpu.turn = None;
                        let reason = if cpu.stopping {
                            Finish::Stopped
                        } else {
                            reason
                        };
                        cpu.stopping = false;
                        if cpu.web.plan.is_some() {
                            self.apply(Event::Worker(g, Worker::Finished { turn }), now);
                            self.planned(reason);
                            return;
                        }
                        let index = self.turns.len().saturating_sub(1);
                        let online = cpu.web.answer.take().is_some();
                        let finished = matches!(reason, Finish::Complete | Finish::Limit);
                        if !finished {
                            self.reveal = None;
                        }
                        if let Some((_, answer)) = self.turns.last_mut() {
                            if online && finished && answer.is_empty() {
                                answer
                                    .push_str("Lucy did not cite a source. See the sources above.");
                            }
                            let suffix = match reason {
                                Finish::Complete if !answer.trim().is_empty() => "",
                                Finish::Complete => "No visible reply.",
                                Finish::Stopped => " [Stopped]",
                                Finish::TooLong => "Shorten the question to fit the model context.",
                                Finish::Limit if answer.trim().is_empty() => {
                                    "The model reached its token limit before producing a visible answer."
                                }
                                Finish::Limit => " [Output limit reached]",
                                Finish::InvalidText => " [Invalid text or reserved control marker]",
                            };
                            answer.push_str(suffix);
                            cpu.complete[index] = !online && suffix.is_empty();
                            if finished && timing.generated > 0 {
                                self.performance[index] = Some(performance(timing));
                            }
                        }
                        Worker::Finished { turn }
                    }
                    _ => return,
                };
                Event::Worker(g, worker)
            }
            Notice::ExitUnconfirmed(g) if cpu.generation == Some(g) => {
                cpu.closing = true;
                cpu.blocked = true;
                self.note = "Model controls are disabled. Copy any chat you need before closing the window.".into();
                return;
            }
            Notice::IdleExpired(g) if cpu.generation == Some(g) && !cpu.closing => {
                // Expiry can race a foreground Send still in the control pipe.
                // Never replay an unacknowledged request.
                if cpu.turn.is_some()
                    && let Some((_, answer)) = self.turns.last_mut()
                {
                    answer.push_str("Model unloaded. Send again when ready.");
                }
                self.unloaded = true;
                cpu.closing = true;
                // Put the core into Closing without echoing a second shutdown.
                Action::Unload.into()
            }
            Notice::Exited(g, failed) if cpu.generation == Some(g) => {
                self.reveal = None;
                self.loaded = None;
                // A normal switch first reaps the old model. Keep a queued
                // plan only until Lucy starts loading.
                if cpu.web.pending.is_some()
                    || (cpu.web.plan.is_some()
                        && (cpu.loading.is_some() || cpu.turn.is_some() || !cpu.closing))
                {
                    cpu.web.abandon();
                    self.note = "Search interrupted. Send again when ready.".into();
                }
                cpu.web.answer = None;
                cpu.generation = None;
                cpu.loading = None;
                cpu.turn = None;
                cpu.closing = false;
                cpu.stopping = false;
                let lost_gpu = cpu.placement.take().is_some_and(|p| p.gpu_layers > 0);
                if let Some(reason) = failed {
                    self.note = if self.npu && reason == LoadError::Device {
                        "Intel AI Boost unavailable. Check the Intel NPU driver and Level Zero runtime.".into()
                    } else if lost_gpu && !self.npu && reason == LoadError::Worker {
                        cpu.vulkan = false;
                        "Vulkan stopped. Retry on CPU when ready.".into()
                    } else {
                        load_message(reason)
                    };
                    if let Some((_, a)) = self.turns.last_mut()
                        && a.is_empty()
                    {
                        a.push_str("No reply. Retry when ready.");
                    }
                }
                Event::EngineExited(g)
            }
            _ => return,
        };
        self.apply(event, now);
    }
}

pub fn connect(ctx: egui::Context, start: Instant) -> io::Result<Arc<Mutex<Session>>> {
    let (tx, rx) = mpsc::sync_channel(4);
    let session = match wire::read::<Notice>(io::stdin().lock(), &mut [0; 1024])? {
        Notice::Inventory(status) => Session::new(tx, status),
        Notice::Npu(model) => {
            let mut status = Status::default();
            status.files[model as usize] = local_llm_core::downloads::Local::Present;
            let mut session = Session::new(tx, status);
            session.npu = true;
            session.cpu.vulkan = false;
            session
        }
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let session = Arc::new(Mutex::new(session));
    let shared = session.clone();
    thread::spawn(move || {
        let mut buf = vec![0; wire::PROMPT + 4];
        let mut pipe = io::stdout().lock();
        for req in rx {
            if send(&mut pipe, &req, &mut buf).is_err() {
                std::process::exit(1);
            }
        }
    });
    thread::spawn(move || {
        let mut buf = vec![0; wire::CONTROL];
        let mut input = io::stdin().lock();
        while let Ok(report) = wire::read::<Notice>(&mut input, &mut buf) {
            let mut s = shared.lock().unwrap();
            if s.closed {
                return;
            }
            if s.npu
                && matches!(
                    report,
                    Notice::Inventory(_) | Notice::Search(..) | Notice::Npu(_)
                )
            {
                std::process::exit(1);
            }
            let token = matches!(report, Notice::Worker(_, Reply::Text(..)));
            let pending = s.reveal.is_some();
            match report {
                Notice::Inventory(status) => s.refresh(status),
                _ => s.notice(report, start.elapsed()),
            }
            // The first visible text wakes the renderer. Subsequent chunks
            // share the already scheduled paint until the display catches up.
            let repaint = !s.hidden && (!token || (!pending && s.reveal.is_some()));
            drop(s);
            if repaint {
                ctx.request_repaint();
            }
        }
        let mut s = shared.lock().unwrap();
        if s.npu {
            s.cpu.generation = None;
            s.cpu.placement = None;
            s.cpu.blocked = true;
            s.note="Intel NPU worker stopped. Run local-llm-npu check and check available memory, then reopen NPU chat.".into();
            drop(s);
            ctx.request_repaint();
            return;
        }
        std::process::exit(1);
    });
    Ok(session)
}

#[test]
fn failed_load_allows_retry_without_replaying_the_failed_turn() {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut status = Status::default();
    status.files[0] = local_llm_core::downloads::Local::Present;
    let mut session = Session::new(tx, status);
    let now = Duration::ZERO;
    let receive = || {
        let Client::Cpu(req) = rx.try_recv().unwrap() else {
            panic!("unexpected model operation")
        };
        req
    };
    let load = |session: &mut Session, text: &str| {
        assert!(session.send(&mut text.to_owned(), now));
        let Command::Load { generation, .. } = receive().command else {
            panic!("expected a new load");
        };
        generation
    };

    let first = load(&mut session, "first");
    session.notice(
        Notice::Exited(
            first,
            Some(LoadError::Memory {
                required: 6 << 30,
                budget: 4 << 30,
            }),
        ),
        now,
    );
    assert!(!session.busy() && session.loaded.is_none());
    assert!(session.note.contains("6.00 GiB") && session.note.contains("4.00 GiB"));

    session.cpu.vulkan = true;
    let retry = load(&mut session, "retry");
    assert_ne!(first, retry);
    session.notice(
        Notice::Worker(
            retry,
            Reply::Ready(Placement {
                gpu_layers: 12,
                layers: 25,
                context: 2048,
            }),
        ),
        now,
    );
    let req = receive();
    assert!(matches!(&req.command, Command::Run { prompt, .. } if prompt == "retry"));
    assert!(req.history.is_empty());
    let Command::Run { turn, .. } = req.command else {
        unreachable!()
    };
    session.notice(
        Notice::Worker(retry, Reply::Text(turn, "partial".into())),
        now,
    );
    session.notice(Notice::Exited(retry, Some(LoadError::Worker)), now);
    assert!(!session.busy() && session.loaded.is_none());
    assert_eq!(session.turns[1].1, "partial");
    assert!(!session.cpu.vulkan);
    assert!(rx.try_recv().is_err());
}

#[test]
fn background_recovery_and_switches_keep_only_complete_turns() {
    let (tx, rx) = mpsc::sync_channel(4);
    let mut s = Session::new(
        tx,
        Status {
            files: [local_llm_core::downloads::Local::Verified; 4],
            ..Status::default()
        },
    );
    let receive = || {
        let Client::Cpu(req) = rx.try_recv().unwrap() else {
            panic!("expected command")
        };
        req
    };
    let mut now = Duration::ZERO;
    let mut prior = None;
    for (index, model) in MODELS.into_iter().enumerate() {
        s.selected = index;
        assert!(s.send(&mut "question".into(), now));
        if let Some(old) = prior {
            assert_eq!(receive().command, Command::Shutdown(old));
            assert!(rx.try_recv().is_err());
            s.notice(Notice::Exited(old, None), now);
        }
        let Command::Load {
            generation,
            model: loaded,
        } = receive().command
        else {
            panic!("load")
        };
        assert_eq!(loaded, model);
        s.notice(
            Notice::Worker(
                generation,
                Reply::Ready(Placement {
                    gpu_layers: 0,
                    layers: 25,
                    context: 2048,
                }),
            ),
            now,
        );
        let req = receive();
        assert_eq!(req.history, s.turns[..index]);
        let Command::Run { turn, .. } = req.command else {
            panic!("run")
        };
        s.focus(false);
        assert!(matches!(rx.try_recv(), Ok(Client::Background(g, true)) if g == generation));
        now += Duration::from_secs(180);
        assert!(rx.try_recv().is_err());
        // Losing focus alone must not stall the stream. A truly hidden
        // window drains the same input without scheduling more paints.
        let hidden = index % 2 == 0;
        s.view(hidden, true);
        let done = now;
        s.notice(
            Notice::Worker(generation, Reply::Text(turn, "answer".into())),
            done,
        );
        s.notice(
            Notice::Worker(
                generation,
                Reply::Done(turn, Finish::Complete, Default::default()),
            ),
            done,
        );
        assert_eq!(s.turns[index].1, "answer");
        assert_eq!(
            s.frame(done).map(|(shown, _)| shown),
            (!hidden).then_some(1)
        );
        s.view(false, true);
        if hidden {
            now += Duration::from_secs(120);
            s.notice(Notice::IdleExpired(generation), now);
            s.focus(true);
            assert!(s.busy());
            s.notice(Notice::Exited(generation, None), now);
            assert!(s.unloaded && s.loaded.is_none() && rx.try_recv().is_err());
            prior = None;
        } else {
            s.focus(true);
            assert!(matches!(rx.try_recv(), Ok(Client::Background(g, false)) if g == generation));
            prior = Some(generation);
        }
    }
    s.apply(Action::Unload, now);
    let Command::Shutdown(id) = receive().command else {
        panic!("shutdown")
    };
    s.notice(Notice::ExitUnconfirmed(id), now);
    assert!(s.cpu.blocked && !s.send(&mut "new".into(), now));
    assert_eq!(s.turns.len(), 4);
    assert!(rx.try_recv().is_err());
}

#[test]
fn acceleration_change_waits_for_idle_and_confirmed_exit() {
    let (tx, rx) = mpsc::sync_channel(2);
    let mut s = Session::new(
        tx,
        Status {
            files: [local_llm_core::downloads::Local::Verified; 4],
            ..Status::default()
        },
    );
    let now = Duration::ZERO;
    s.apply(Action::Load(Model::Large), now);
    let Client::Cpu(Request {
        command: Command::Load { generation, .. },
        vulkan: true,
        ..
    }) = rx.try_recv().unwrap()
    else {
        panic!()
    };
    s.cpu.vulkan = false;
    s.reload(now);
    assert!(rx.try_recv().is_err());
    s.notice(
        Notice::Worker(
            generation,
            Reply::Ready(Placement {
                gpu_layers: 0,
                layers: 33,
                context: 8192,
            }),
        ),
        now,
    );
    s.turns.push(("question".into(), "reply".into()));
    s.reload(now);
    assert!(
        matches!(rx.try_recv(), Ok(Client::Cpu(Request { command: Command::Shutdown(g), .. })) if g == generation)
    );
    assert!(rx.try_recv().is_err());
    s.notice(Notice::Exited(generation, None), now);
    assert!(
        matches!(rx.try_recv(), Ok(Client::Cpu(Request {command:Command::Load {generation:g, model:Model::Large},vulkan:false,..})) if g!=generation)
    );
    assert_eq!(s.turns[0].1, "reply");
}
