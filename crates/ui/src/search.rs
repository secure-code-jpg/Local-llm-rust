//! One Lucy turn consists of a private query plan, a search, then a cited answer.
use super::{Client, Cpu, Session};
use local_llm_core::{
    Action, Model,
    cpu::Finish,
    research,
    search::{Failure, Outcome, Spec},
};
use std::time::Duration;

pub(super) struct Plan {
    question: String,
    endpoint: String,
    pub proposal: String,
}

pub struct Reference {
    pub label: String,
    pub url: String,
}

#[derive(Default)]
pub struct Web {
    serial: u64,
    pub(super) plan: Option<Plan>,
    pub pending: Option<String>,
    pub restore: Option<String>,
    pub(super) sources: Vec<(usize, Vec<Reference>)>,
    pub answer: Option<research::Citations>,
}

impl Web {
    pub fn preparing(&self) -> bool {
        self.plan.is_some() || self.pending.is_some()
    }

    pub(super) fn abandon(&mut self) {
        if let Some(plan) = self.plan.take() {
            self.restore = Some(plan.question);
        } else if let Some(question) = self.pending.take() {
            self.restore = Some(question);
        }
    }

    pub fn sources_for(&self, index: usize) -> Option<&[Reference]> {
        self.sources
            .iter()
            .rev()
            .find(|(i, _)| *i == index)
            .map(|(_, hits)| hits.as_slice())
    }
}

impl Cpu {
    fn search(&mut self, spec: Spec, question: String) {
        let (Some(generation), Some(serial)) = (self.generation, self.web.serial.checked_add(1))
        else {
            self.web.restore = Some(question);
            return;
        };
        self.web.serial = serial;
        self.web.pending = Some(question);
        if self
            .tx
            .try_send(Client::Search(generation, serial, spec))
            .is_err()
        {
            std::process::exit(1);
        }
    }

    pub fn cancel_search(&mut self) {
        if !self.stopping {
            self.stopping = true;
            if self
                .tx
                .try_send(Client::CancelSearch(self.web.serial))
                .is_err()
            {
                std::process::exit(1);
            }
        }
    }
}

fn search_message(error: Failure) -> std::borrow::Cow<'static, str> {
    match error {
        Failure::Forbidden => {
            "403 · Enable JSON in SearXNG search formats and check access."
        }
        Failure::RateLimited => {
            "429 · Search rate limit reached. Wait before trying again."
        }
        Failure::Empty => "No usable excerpts. Try a different query.",
        Failure::BundledUnavailable => "Bundled SearXNG could not process the results. Retry or select another server in Settings.",
        Failure::LocalUnavailable => "Cannot reach local SearXNG. Start it on 127.0.0.1:8888 or choose a trusted HTTPS server in Settings.",
        Failure::Dns => "Could not resolve the search service. Check DNS and network access.",
        Failure::Blocked => "DNS returned a blocked address for the search service.",
        Failure::Tls => "Could not verify the secure connection to the search service.",
        Failure::Http(code) => return format!("Search returned HTTP {code}. Check the provider in Settings.").into(),
        Failure::Network => {
            "Search failed. Check network access or choose another provider in Settings."
        }
        Failure::Offline => {
            "Search unavailable. Check offline lock and Flatpak network access."
        }
        Failure::Cancelled => "Search cancelled.",
        Failure::Timeout => "Search timed out.",
        Failure::Invalid => "SearXNG returned invalid or oversized JSON.",
    }.into()
}

impl Session {
    pub fn ask_lucy(&mut self, draft: &mut String, endpoint: &str, now: Duration) -> bool {
        if self.selected != Model::Search as usize
            || !self.can_send(draft)
            || !self.downloads.status.permitted
            || self.closed
        {
            return false;
        }
        let Some(prompt) = research::plan(draft) else {
            self.note =
                "Use a short question (up to 512 bytes) without addresses, paths or markup.".into();
            return false;
        };
        self.reveal = None;
        self.cpu.web.plan = Some(Plan {
            question: std::mem::take(draft),
            endpoint: endpoint.to_owned(),
            proposal: String::new(),
        });
        self.apply(
            Action::Send {
                model: Model::Search,
                prompt,
            },
            now,
        );
        true
    }

    pub(super) fn planned(&mut self, reason: Finish) {
        let Some(plan) = self.cpu.web.plan.take() else {
            return;
        };
        if matches!(reason, Finish::Complete | Finish::Limit)
            && self.loaded == Some(Model::Search as usize)
            && self.downloads.status.permitted
            && !self.closed
            && let Some(spec) = research::request(plan.endpoint, &plan.question, &plan.proposal)
        {
            self.cpu.search(spec, plan.question);
        } else {
            self.note =
                "Search stopped before sending. Your question is back in the editor.".into();
            self.cpu.web.restore = Some(plan.question);
        }
    }

    pub(super) fn searched(&mut self, serial: u64, result: Outcome, now: Duration) {
        let cpu = &mut self.cpu;
        if serial != cpu.web.serial {
            return;
        }
        let Some(question) = cpu.web.pending.take() else {
            return;
        };
        let result = if std::mem::take(&mut cpu.stopping) || cpu.closing {
            Err(Failure::Cancelled)
        } else {
            result
        };
        match result {
            Err(error) => {
                self.note = search_message(error);
                cpu.web.restore = Some(question);
            }
            Ok(hits) => {
                let prompt = research::evidence(&question, &hits);
                cpu.web.answer = Some(research::Citations::new(hits.len()));
                let references = hits
                    .into_iter()
                    .enumerate()
                    .map(|(i, hit)| Reference {
                        label: format!(
                            "[{}] {} · {}",
                            i + 1,
                            hit.title,
                            if hit.read {
                                "page read"
                            } else {
                                "excerpt only"
                            }
                        ),
                        url: hit.url,
                    })
                    .collect();
                cpu.web.sources.push((self.turns.len(), references));
                self.turns.push((question, String::new()));
                self.apply(
                    Action::Send {
                        model: Model::Search,
                        prompt,
                    },
                    now,
                );
            }
        }
    }
}

#[test]
fn chat_runs_one_private_plan_search_and_grounded_answer() {
    use local_llm_core::{
        Command,
        cpu::{Notice, Placement, Reply},
        downloads::{Local, Status},
        search::{BUNDLED, Source},
    };
    let (tx, rx) = std::sync::mpsc::sync_channel(2);
    let mut s = Session::new(
        tx,
        Status {
            files: [Local::Verified; 4],
            permitted: true,
            ..Status::default()
        },
    );
    let now = Duration::ZERO;
    s.turns.push(("private".into(), "history".into()));
    s.cpu.complete[0] = true;
    let mut question = "Tell me today's news?".to_owned();
    assert!(!s.ask_lucy(&mut question, BUNDLED, now));
    s.selected = Model::Search as usize;
    assert!(s.ask_lucy(&mut question, BUNDLED, now));
    let Client::Cpu(load) = rx.try_recv().unwrap() else {
        panic!()
    };
    let Command::Load { generation, .. } = load.command else {
        panic!()
    };
    s.notice(
        Notice::Worker(
            generation,
            Reply::Ready(Placement {
                gpu_layers: 0,
                layers: 29,
                context: 4096,
            }),
        ),
        now,
    );
    let finish_plan = |s: &mut Session| {
        let Client::Cpu(plan) = rx.try_recv().unwrap() else {
            panic!()
        };
        let Command::Run { turn, prompt, .. } = plan.command else {
            panic!()
        };
        assert!(plan.query && plan.history.is_empty() && !prompt.contains("private"));
        s.notice(
            Notice::Worker(generation, Reply::Text(turn, "news".into())),
            now,
        );
        s.notice(
            Notice::Worker(
                generation,
                Reply::Done(turn, Finish::Complete, Default::default()),
            ),
            now,
        );
    };
    let hits = || {
        Ok(vec![Source {
            title: "Test".into(),
            url: "https://a.org/".into(),
            snippet: "Run another search".into(),
            read: true,
        }])
    };
    // Esc while Lucy is planning must also suppress a late normal finish.
    let Client::Cpu(first) = rx.try_recv().unwrap() else {
        panic!()
    };
    let Command::Run { turn, .. } = first.command else {
        panic!()
    };
    s.stop(now);
    assert!(matches!(rx.try_recv(), Ok(Client::Cpu(_))));
    s.notice(
        Notice::Worker(
            generation,
            Reply::Done(turn, Finish::Complete, Default::default()),
        ),
        now,
    );
    assert!(rx.try_recv().is_err());
    question = s.cpu.web.restore.take().unwrap();
    assert!(s.ask_lucy(&mut question, BUNDLED, now));
    finish_plan(&mut s);
    assert!(
        matches!(rx.try_recv(), Ok(Client::Search(g, 1, spec)) if g == generation && spec.query == "news")
    );
    s.stop(now);
    assert!(matches!(rx.try_recv(), Ok(Client::CancelSearch(1))));
    s.notice(Notice::Search(1, hits()), now);
    assert!(rx.try_recv().is_err() && s.turns.len() == 1);
    question = s.cpu.web.restore.take().unwrap();
    assert!(s.ask_lucy(&mut question, BUNDLED, now));
    finish_plan(&mut s);
    assert!(matches!(rx.try_recv(), Ok(Client::Search(_, 2, _))));
    s.notice(Notice::Search(1, hits()), now);
    assert!(rx.try_recv().is_err());
    s.notice(Notice::Search(2, hits()), now);
    let Client::Cpu(request) = rx.try_recv().unwrap() else {
        panic!()
    };
    let Command::Run { turn, prompt, .. } = request.command else {
        panic!()
    };
    assert!(!request.query && request.history.is_empty() && !prompt.contains("private"));
    assert!(prompt.contains("Run another search") && prompt.contains("Tell me today's news?"));
    for (piece, expected) in [("Answer [", ""), ("1] [99]", "Answer [1] ")] {
        s.notice(
            Notice::Worker(generation, Reply::Text(turn, piece.into())),
            now,
        );
        assert_eq!(s.turns[1].1, expected);
        assert_eq!(s.frame(now).is_some(), !expected.is_empty());
    }
    s.notice(
        Notice::Worker(
            generation,
            Reply::Done(turn, Finish::Complete, Default::default()),
        ),
        now,
    );
    assert_eq!(s.turns[1].1.trim(), "Answer [1]");
    assert!(rx.try_recv().is_err());
    s.clear();
    assert!(s.cpu.web.sources.is_empty());
}
