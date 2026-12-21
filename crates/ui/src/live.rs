//! Only the offline UI owns visible chat. No model handles cross these pipes.
#[path = "search.rs"]
pub mod search;
use crate::demo::{Install, Session};
use eframe::egui;
use local_llm_core::{
    Command, Event, Id, Worker,
    cpu::{Client, Finish, Notice, Placement, Reply, Request, send},
    wire,
};
use std::{
    io,
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

pub struct Cpu {
    tx: mpsc::SyncSender<Client>,
    pub web: search::Web,
    generation: Option<Id>,
    loading: Option<usize>,
    turn: Option<Id>,
    stopping: bool,
    closing: bool,
    pub blocked: bool,
    complete: [bool; 32],
    pub demo_turns: usize,
    pub vulkan: bool,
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
            Some("Searching…")
        } else if self.loading.is_some() {
            Some("Checking and loading…")
        } else if self.web.answer.is_some() {
            Some("Answering from excerpts…")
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
        note: &mut &'static str,
    ) {
        let mut history = Vec::new();
        match &command {
            Command::Load { generation, model } => {
                *note = "";
                self.generation = Some(*generation);
                self.loading = Some(*model as usize);
            }
            Command::Run { turn, .. } => {
                self.turn = Some(*turn);
                *note = "";
                // Even worst-case JSON escaping must fit one prompt frame.
                let mut left = local_llm_core::cpu::HISTORY;
                if self.web.answer.is_none() {
                    for (i, pair) in turns.iter().enumerate().rev().skip(1) {
                        if !self.complete[i] {
                            continue;
                        }
                        let size = pair.0.len() + pair.1.len();
                        if size > left {
                            *note = "Older turns were left out of this response.";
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
        let vulkan = self.vulkan && matches!(command, Command::Load { .. });
        if self
            .tx
            .try_send(Client::Cpu(Request {
                command,
                history,
                vulkan,
            }))
            .is_err()
        {
            // Losing the control channel must also end the portal session.
            std::process::exit(1);
        }
    }
}

impl Session {
    pub fn attach(&mut self, tx: &mpsc::SyncSender<Client>, inventory: [bool; 4]) {
        if self.cpu.is_none() && !inventory.contains(&true) {
            return;
        }
        self.files = inventory.map(|installed| {
            if installed {
                Install::Ready
            } else {
                Install::Empty
            }
        });
        if self.cpu.is_some() {
            return;
        }
        self.cpu = Some(Cpu {
            demo_turns: self.turns.len(),
            vulkan: false,
            placement: None,
            tx: tx.clone(),
            web: search::Web::default(),
            generation: None,
            loading: None,
            turn: None,
            stopping: false,
            closing: false,
            blocked: false,
            complete: [false; 32],
        });
    }

    pub fn clear(&mut self) {
        self.turns.clear();
        self.note = "";
        if let Some(cpu) = &mut self.cpu {
            cpu.complete.fill(false);
            cpu.demo_turns = 0;
            cpu.web.sources.clear();
            cpu.web.answer = None;
        }
    }
    fn notice(&mut self, msg: Notice, now: Duration) {
        let Some(cpu) = &mut self.cpu else { return };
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
                        self.note = "Older turns were left out of this response.";
                        return;
                    }
                    Reply::Done(turn, reason) if cpu.turn == Some(turn) => {
                        cpu.turn = None;
                        let reason = if cpu.stopping {
                            Finish::Stopped
                        } else {
                            reason
                        };
                        cpu.stopping = false;
                        let index = self.turns.len().saturating_sub(1);
                        let raw = cpu.web.answer.take();
                        if let Some((_, answer)) = self.turns.last_mut() {
                            if let Some(raw) = &raw
                                && let Some(hits) = cpu.web.sources_for(index)
                                && matches!(reason, Finish::Complete | Finish::Limit)
                            {
                                *answer = search::citations(raw, hits.len());
                            }
                            let suffix = match reason {
                                Finish::Complete if !answer.trim().is_empty() => "",
                                Finish::Complete => "No visible reply.",
                                Finish::Stopped => " [Stopped]",
                                Finish::TooLong => "Shorten the question to fit the model context.",
                                Finish::Limit => " [Output limit reached]",
                                Finish::InvalidText => " [Invalid text or reserved control marker]",
                            };
                            answer.push_str(suffix);
                            cpu.complete[index] = raw.is_none() && suffix.is_empty();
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
                self.note = "Model controls are disabled. Copy any chat you need before closing the window.";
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
                local_llm_core::Action::Unload.into()
            }
            Notice::Exited(g, failed) if cpu.generation == Some(g) => {
                self.loaded = None;
                if cpu.web.pending.is_some() {
                    cpu.web.restore = cpu.web.pending.take();
                    self.note = "Search interrupted. Review the query again.";
                }
                cpu.web.answer = None;
                cpu.generation = None;
                cpu.loading = None;
                cpu.turn = None;
                cpu.closing = false;
                cpu.stopping = false;
                let lost_gpu = cpu.placement.take().is_some_and(|p| p.gpu_layers > 0);
                if failed {
                    self.note = if lost_gpu {
                        cpu.vulkan = false;
                        "Vulkan stopped. Retry on CPU when ready."
                    } else {
                        "Worker failed. Check memory and model files or try a smaller preset in Models."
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

pub fn connect(
    shared: Arc<(Mutex<Session>, Condvar)>,
    ctx: egui::Context,
    start: Instant,
) -> io::Result<mpsc::SyncSender<Client>> {
    let (tx, rx) = mpsc::sync_channel(4);
    let Notice::Inventory(status) = wire::read(io::stdin().lock(), &mut [0; 1024])? else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    shared.0.lock().unwrap().inventory = Some(status);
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
            let mut s = shared.0.lock().unwrap();
            if s.closed {
                return;
            }
            let buffered = matches!(report, Notice::Worker(_, Reply::Text(..)))
                && s.cpu.as_ref().is_some_and(|cpu| cpu.web.answer.is_some());
            match report {
                Notice::Inventory(status) => s.inventory = Some(status),
                _ => s.notice(report, start.elapsed()),
            }
            let repaint = !s.background && !buffered;
            drop(s);
            if repaint {
                ctx.request_repaint();
            }
        }
        std::process::exit(1);
    });
    Ok(tx)
}

#[test]
fn failed_load_allows_retry_without_replaying_the_failed_turn() {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut session = Session::default();
    session.attach(&tx, [true, false, false, false]);
    let now = Duration::ZERO;
    let receive = || {
        let Client::Cpu(req) = rx.try_recv().unwrap() else {
            panic!("unexpected model operation")
        };
        req
    };
    let load = |session: &mut Session, text: &str| {
        assert!(session.send(0, &mut text.to_owned(), now));
        let Command::Load { generation, .. } = receive().command else {
            panic!("expected a new load");
        };
        generation
    };

    let first = load(&mut session, "first");
    session.notice(Notice::Exited(first, true), now);
    assert!(!session.busy() && session.loaded.is_none());
    assert!(!session.note.is_empty());

    session.cpu.as_mut().unwrap().vulkan = true;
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
    session.notice(Notice::Exited(retry, true), now);
    assert!(!session.busy() && session.loaded.is_none());
    assert_eq!(session.turns[1].1, "partial");
    assert!(!session.cpu.as_ref().unwrap().vulkan);
    assert!(rx.try_recv().is_err());
}

#[test]
fn background_recovery_and_switches_keep_only_complete_turns() {
    use crate::demo::MODELS;
    let (tx, rx) = mpsc::sync_channel(4);
    let mut s = Session::default();
    s.attach(&tx, [true; 4]);
    let receive = || {
        let Client::Cpu(req) = rx.try_recv().unwrap() else {
            panic!("expected command")
        };
        req
    };
    let mut now = Duration::ZERO;
    let mut prior = None;
    for (index, model) in MODELS.into_iter().enumerate() {
        assert!(s.send(index, &mut "question".into(), now));
        if let Some(old) = prior {
            assert_eq!(receive().command, Command::Shutdown(old));
            assert!(rx.try_recv().is_err());
            s.notice(Notice::Exited(old, false), now);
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
        s.focus(false, now);
        assert!(matches!(rx.try_recv(), Ok(Client::Background(g, true)) if g == generation));
        now += Duration::from_secs(180);
        s.tick(now);
        assert!(rx.try_recv().is_err());
        let done = now;
        s.notice(
            Notice::Worker(generation, Reply::Text(turn, "answer".into())),
            done,
        );
        s.notice(
            Notice::Worker(generation, Reply::Done(turn, Finish::Complete)),
            done,
        );
        assert!(s.deadline().is_none());
        if index % 2 == 0 {
            now += Duration::from_secs(120);
            s.notice(Notice::IdleExpired(generation), now);
            s.focus(true, now);
            assert!(s.busy());
            s.notice(Notice::Exited(generation, false), now);
            assert!(s.unloaded && s.loaded.is_none() && rx.try_recv().is_err());
            prior = None;
        } else {
            s.focus(true, done);
            assert!(matches!(rx.try_recv(), Ok(Client::Background(g, false)) if g == generation));
            prior = Some(generation);
        }
    }
    s.apply(local_llm_core::Action::Unload, now);
    let Command::Shutdown(id) = receive().command else {
        panic!("shutdown")
    };
    s.notice(Notice::ExitUnconfirmed(id), now);
    assert!(s.blocked() && !s.send(0, &mut "new".into(), now));
    assert_eq!(s.turns.len(), 4);
    assert!(rx.try_recv().is_err());
}
