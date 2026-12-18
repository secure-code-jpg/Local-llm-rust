//! Bounded text-only CPU protocol. Model identity travels separately from text.
use super::{
    Command, Id,
    wire::{self, Direction, Message},
};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};

pub const ANSWER: usize = 64 * 1024;
pub const HISTORY: usize = 128 * 1024;
pub const QUESTION: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub command: Command,
    pub history: Vec<(String, String)>,
}

impl Message for Request {
    const DIRECTION: Direction = Direction::Ui;
    const MAX: usize = wire::PROMPT;
    fn valid(&self, size: usize) -> bool {
        match &self.command {
            Command::Run { prompt, .. } => {
                !prompt.trim().is_empty()
                    && prompt.len() <= QUESTION
                    && self.history.len() <= 32
                    && self
                        .history
                        .iter()
                        .try_fold(0usize, |n, (q, a)| {
                            n.checked_add(q.len())?.checked_add(a.len())
                        })
                        .is_some_and(|n| n <= HISTORY)
            }
            _ => self.history.is_empty() && size <= wire::CONTROL,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct ToWorker(pub Request);
impl Message for ToWorker {
    const DIRECTION: Direction = Direction::ToInference;
    const MAX: usize = wire::PROMPT;
    fn valid(&self, size: usize) -> bool {
        self.0.valid(size)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finish {
    Complete,
    Stopped,
    TooLong,
    Limit,
    InvalidText,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Reply {
    Ready,
    Trimmed(Id),
    Text(Id, String),
    Done(Id, Finish),
}
impl Message for Reply {
    const DIRECTION: Direction = Direction::Inference;
    fn valid(&self, _: usize) -> bool {
        !matches!(self, Self::Text(_, text) if text.is_empty() || text.len() > wire::TOKEN)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Notice {
    Inventory([bool; 4]),
    Worker(Id, Reply),
    Exited(Id, bool),
}
impl Message for Notice {
    const DIRECTION: Direction = Direction::ToUi;
    fn valid(&self, size: usize) -> bool {
        match self {
            Self::Worker(_, reply) => reply.valid(size),
            _ => size <= wire::CONTROL,
        }
    }
}

pub fn send<T: Message>(output: &mut impl Write, frame: &T, scratch: &mut [u8]) -> io::Result<()> {
    output.write_all(wire::encode(frame, scratch)?)?;
    output.flush()
}
