//! Exactly one outstanding turn. No history, paths, tools or network requests.
use local_llm_core::{
    Action, Command, Event, Id, Model, State, Worker,
    cpu::{self, Client, Finish, Notice, Reply, Request},
    wire,
};
use std::{io, time::Duration};

pub struct Session {
    state: State,
    active: Option<Id>,
    scratch: Vec<u8>,
}

impl Session {
    pub fn connect() -> io::Result<Self> {
        let mut s = Self {
            state: State::new(false),
            active: None,
            scratch: vec![0; wire::PROMPT + 4],
        };
        super::ensure(
            matches!(s.read()?, Notice::Npu(Model::Fast)),
            "expected the Fast NPU worker",
        )?;
        Ok(s)
    }
    fn read(&mut self) -> io::Result<Notice> {
        wire::read(io::stdin().lock(), &mut self.scratch).map_err(|_| {
            io::Error::other(
                "lost the NPU worker. Check Intel Level Zero, device permissions and memory",
            )
        })
    }
    fn send(&mut self, action: Action) -> io::Result<Id> {
        let command = self
            .state
            .apply(Duration::ZERO, action)
            .engine
            .ok_or_else(|| io::Error::other("session unavailable"))?;
        let id = match &command {
            Command::Load { generation, .. } | Command::Shutdown(generation) => *generation,
            Command::Run { turn, .. } => *turn,
            _ => return Err(io::Error::other("unexpected command")),
        };
        cpu::send(
            &mut io::stdout().lock(),
            &Client::Cpu(Request {
                command,
                vulkan: false,
                query: false,
                history: Vec::new(),
            }),
            &mut self.scratch,
        )?;
        Ok(id)
    }
    pub fn loaded(&self) -> bool {
        self.active.is_some()
    }
    pub fn unload(&mut self) -> io::Result<()> {
        let id = self.send(Action::Unload)?;
        super::ensure(
            matches!(self.read()?,Notice::Exited(g,None) if id==g),
            "worker failed to unload",
        )?;
        let _ = self.state.apply(Duration::ZERO, Event::EngineExited(id));
        self.active = None;
        Ok(())
    }
    pub fn infer(&mut self, prompt: String) -> io::Result<String> {
        let generation = if let Some(id) = self.active {
            id
        } else {
            let id = self.send(Action::Load(Model::Fast))?;
            match self.read()? {
                Notice::Worker(g, Reply::Ready(p)) if g == id && p.layers == p.gpu_layers => (),
                Notice::Exited(g, Some(reason)) if g == id => {
                    return Err(io::Error::other(format!("NPU load failed ({reason:?})")));
                }
                _ => return Err(io::Error::other("NPU placement not confirmed")),
            }
            let _ = self
                .state
                .apply(Duration::ZERO, Event::Worker(id, Worker::Ready));
            self.active = Some(id);
            id
        };
        let turn = self.send(Action::Send {
            model: Model::Fast,
            prompt,
        })?;
        let mut answer = String::new();
        loop {
            match self.read()? {
                Notice::Worker(g, Reply::Text(t, text))
                    if g == generation && t == turn && text.len() <= cpu::ANSWER - answer.len() =>
                {
                    answer.push_str(&text)
                }
                Notice::Worker(g, Reply::Done(t, finish, _)) if g == generation && t == turn => {
                    let _ = self
                        .state
                        .apply(Duration::ZERO, Event::Worker(g, Worker::Finished { turn }));
                    if finish != Finish::Complete {
                        eprintln!("Skipped incomplete response ({finish:?})");
                        answer.clear();
                    }
                    return Ok(answer);
                }
                _ => return Err(io::Error::other("invalid NPU response")),
            }
        }
    }
}
