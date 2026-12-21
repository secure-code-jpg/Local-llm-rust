//! Session state and optional offline simulator. No file, HTTP or native model handles.
use local_llm_core::{Action, Command, Event, Id, State, Worker};
use std::time::Duration;

pub use local_llm_core::downloads::MODELS;
pub const NAMES: [&str; 4] = ["Fast", "Search", "Medium", "Large"];
pub const LIMIT: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Install {
    Empty,
    Paused(u8),
    Download(u8),
    Checking,
    Ready,
}

enum Task {
    Load(Id),
    Stream(Id, Id, usize),
}
const WORDS: &[&str] = &[
    "This ",
    "is ",
    "a ",
    "simulated ",
    "reply. ",
    "Your ",
    "message ",
    "stayed ",
    "on ",
    "this ",
    "device. ",
    "Try ",
    "switching ",
    "models ",
    "or ",
    "unloading ",
    "from ",
    "the ",
    "toolbar.",
];

pub struct Session {
    pub inventory: Option<local_llm_core::downloads::Status>,
    pub cpu: Option<crate::live::Cpu>,
    pub note: &'static str,
    core: State,
    task: Option<(Duration, Task)>,
    pub loaded: Option<usize>,
    pub turns: Vec<(String, String)>,
    pub files: [Install; 4],
    pub transfer: Option<(usize, Duration)>,
    pub failure: Option<usize>,
    pub background: bool,
    pub closed: bool,
    pub unloaded: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            inventory: None,
            cpu: None,
            note: "",
            core: State::new(false),
            task: None,
            loaded: None,
            turns: Vec::new(),
            files: [Install::Empty; 4],
            transfer: None,
            failure: None,
            background: false,
            closed: false,
            unloaded: false,
        }
    }
}

impl Session {
    pub fn blocked(&self) -> bool {
        self.cpu.as_ref().is_some_and(|cpu| cpu.blocked)
    }
    pub fn busy(&self) -> bool {
        self.task.is_some() || self.cpu.as_ref().and_then(|c| c.status()).is_some()
    }
    pub fn status(&self) -> &'static str {
        if let Some(status) = self.cpu.as_ref().and_then(|c| c.status()) {
            return status;
        }
        match self.task {
            Some((_, Task::Load(_))) => "Loading…",
            Some((_, Task::Stream(..))) => "Streaming",
            None if self.loaded.is_some() => "Ready",
            None if self.unloaded => "Unloaded after 2 minutes",
            None => "No model loaded",
        }
    }
    pub fn start(&mut self, i: usize, now: Duration) {
        if self.cpu.is_some() || self.transfer.is_some() {
            return;
        }
        let done = match self.files[i] {
            Install::Empty => 0,
            Install::Paused(p) => p,
            _ => return,
        };
        self.files[i] = Install::Download(done);
        self.transfer = Some((i, now + Duration::from_millis(150)));
        self.failure = None;
    }
    pub fn cancel(&mut self) {
        if let Some((i, _)) = self.transfer.take() {
            self.files[i] = Install::Paused(match self.files[i] {
                Install::Download(p) => p,
                _ => 99,
            });
        }
    }
    pub fn deadline(&self) -> Option<Duration> {
        [
            self.task.as_ref().map(|t| t.0),
            self.demo_idle().map(|t| t.at),
            self.transfer.map(|t| t.1),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    // The supervisor owns the live worker's clock, even when Wayland stops painting.
    fn demo_idle(&self) -> Option<local_llm_core::Timer> {
        self.core.idle_timer().filter(|_| self.cpu.is_none())
    }
    pub fn focus(&mut self, foreground: bool, now: Duration) {
        self.tick(now);
        if foreground == self.background {
            self.background = !foreground;
            if let Some(cpu) = &self.cpu {
                cpu.background(self.background);
                return;
            }
            self.apply(
                if foreground {
                    Action::Foreground
                } else {
                    Action::Background
                },
                now,
            );
        }
    }
    pub fn tick(&mut self, now: Duration) {
        if let Some(timer) = self.demo_idle()
            && now >= timer.at
        {
            self.apply(timer, now);
            self.unloaded = true;
        }
        if let Some((i, at)) = self.transfer
            && now >= at
        {
            let step = Duration::from_millis(150);
            match self.files[i] {
                Install::Download(p) if p < 95 => {
                    self.files[i] = Install::Download(p + 5);
                    self.transfer = Some((i, now + step));
                }
                Install::Download(_) => {
                    self.files[i] = Install::Checking;
                    self.transfer = Some((i, now + step * 5));
                }
                _ => {
                    self.files[i] = Install::Ready;
                    self.transfer = None;
                }
            }
        }
        if self.task.as_ref().is_some_and(|t| now >= t.0)
            && let Some((_, task)) = self.task.take()
        {
            match task {
                Task::Load(id) => self.apply(Event::Worker(id, Worker::Ready), now),
                Task::Stream(id, turn, n) => {
                    if let Some(word) = WORDS.get(n) {
                        self.apply(
                            Event::Worker(
                                id,
                                Worker::Token {
                                    turn,
                                    text: (*word).into(),
                                },
                            ),
                            now,
                        );
                        self.task = Some((
                            now + Duration::from_millis(115),
                            Task::Stream(id, turn, n + 1),
                        ));
                    } else {
                        self.apply(Event::Worker(id, Worker::Finished { turn }), now);
                    }
                }
            }
        }
    }
    pub fn send(&mut self, i: usize, draft: &mut String, now: Duration) -> bool {
        if self.busy()
            || self.files[i] != Install::Ready
            || self.turns.len() >= 32
            || draft.trim().is_empty()
            || draft.len() > LIMIT
        {
            return false;
        }
        let prompt = std::mem::take(draft);
        self.turns.push((prompt.clone(), String::new()));
        self.apply(
            Action::Send {
                model: MODELS[i],
                prompt,
            },
            now,
        );
        true
    }
    pub fn stop(&mut self, now: Duration) {
        if let Some(cpu) = &mut self.cpu
            && cpu.web.pending.is_some()
        {
            cpu.cancel_search();
            return;
        }
        if self.busy() && !self.blocked() {
            if self.cpu.as_ref().is_none_or(|cpu| cpu.awaiting_load())
                && let Some((_, answer)) = self.turns.last_mut()
                && (answer.is_empty() || matches!(self.task, Some((_, Task::Stream(..)))))
            {
                answer.push_str(" [Stopped]");
            }
            self.apply(Action::Stop, now);
        }
    }
    pub fn apply<'a>(&mut self, event: impl Into<Event<'a>>, now: Duration) {
        let out = self.core.apply(now, event);
        if let Some(text) = out.token
            && let Some((_, answer)) = self.turns.last_mut()
        {
            let target = self
                .cpu
                .as_mut()
                .and_then(|cpu| cpu.web.answer.as_mut())
                .unwrap_or(answer);
            target.push_str(&text);
        }
        if let Some(model) = out.delete {
            self.files[model as usize] = Install::Empty;
        }
        if let Some(cpu) = &mut self.cpu {
            if let Some(cmd) = out.engine {
                let loading = matches!(cmd, Command::Load { .. });
                cpu.dispatch(cmd, &self.turns, &mut self.note);
                if loading {
                    self.unloaded = false;
                    if self.background {
                        cpu.background(true);
                    }
                }
            }
            return;
        }
        match out.engine {
            Some(Command::Load { generation, model }) => {
                self.unloaded = false;
                self.loaded = Some(model as usize);
                self.task = Some((now + Duration::from_millis(750), Task::Load(generation)));
            }
            Some(Command::Run {
                generation, turn, ..
            }) => self.task = Some((now, Task::Stream(generation, turn, 0))),
            Some(Command::Stop { generation, turn }) => {
                self.task = None;
                self.apply(Event::Worker(generation, Worker::Finished { turn }), now);
            }
            Some(Command::Shutdown(id)) => {
                self.loaded = None;
                self.task = None;
                self.apply(Event::EngineExited(id), now);
            }
            None => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ZERO: Duration = Duration::ZERO;
    #[test]
    fn hidden_stream_finishes_and_expires_without_paint() {
        let mut s = Session::default();
        s.files[0] = Install::Ready;
        assert!(s.send(0, &mut "Hello 🌍".to_owned(), ZERO));
        s.focus(false, ZERO);
        while s.busy() {
            s.tick(s.deadline().unwrap());
        }
        assert_eq!(s.turns[0].1, WORDS.concat());
        let deadline = s.deadline().unwrap();
        s.focus(true, deadline);
        assert_eq!(s.loaded, None);
        assert_eq!(s.deadline(), None);
    }
    #[test]
    fn partial_never_loads_and_stop_cancels() {
        let mut s = Session::default();
        s.start(2, ZERO);
        s.tick(s.deadline().unwrap());
        s.cancel();
        let mut input = "Draft".to_string();
        assert!(!s.send(2, &mut input, ZERO));
        assert_eq!(input, "Draft");
        s.start(2, ZERO);
        while let Some(at) = s.deadline() {
            s.tick(at);
        }
        assert!(s.send(2, &mut input, Duration::from_secs(5)));
        s.stop(Duration::from_secs(6));
        assert!(!s.busy());
        assert_eq!(s.loaded, None);
    }
}
