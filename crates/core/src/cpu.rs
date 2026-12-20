//! Bounded text-only CPU protocol. Model identity travels separately from text.
use super::{
    Command, Id, downloads,
    wire::{self, Direction, Message},
};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};

pub const ANSWER: usize = 64 * 1024;
// Even maximally escaped JSON plus the current question must fit one frame.
pub const HISTORY: usize = 32 * 1024;
pub const QUESTION: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub command: Command,
    #[serde(deserialize_with = "read_history")]
    pub history: Vec<(String, String)>,
}

fn read_history<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Vec<(String, String)>, D::Error> {
    struct Turns;
    impl<'de> serde::de::Visitor<'de> for Turns {
        type Value = Vec<(String, String)>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("at most 32 complete turns")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> Result<Self::Value, A::Error> {
            let mut turns = Vec::new();
            while let Some(pair) = seq.next_element()? {
                if turns.len() == 32 {
                    return Err(serde::de::Error::custom("history limit"));
                }
                turns.push(pair);
            }
            Ok(turns)
        }
    }
    input.deserialize_seq(Turns)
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
#[serde(deny_unknown_fields)]
pub enum Client {
    Cpu(Request),
    Models(downloads::Request),
}
impl Message for Client {
    const DIRECTION: Direction = Direction::Ui;
    const MAX: usize = wire::PROMPT;
    fn valid(&self, size: usize) -> bool {
        match self {
            Self::Cpu(request) => request.valid(size),
            Self::Models(_) => size <= downloads::FRAME - 4,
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
pub enum Reply<S = String> {
    Ready,
    Trimmed(Id),
    Text(Id, S),
    Done(Id, Finish),
}
impl<S: Serialize + AsRef<str>> Message for Reply<S> {
    const DIRECTION: Direction = Direction::Inference;
    fn valid(&self, _: usize) -> bool {
        !matches!(self, Self::Text(_, text) if text.as_ref().is_empty() || text.as_ref().len() > wire::TOKEN)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Notice {
    Inventory(downloads::Status),
    Worker(Id, Reply),
    Exited(Id, bool),
}
impl Message for Notice {
    const DIRECTION: Direction = Direction::ToUi;
    fn valid(&self, size: usize) -> bool {
        match self {
            Self::Worker(_, reply) => reply.valid(size),
            Self::Inventory(_) => size <= downloads::FRAME - 4,
            _ => size <= wire::CONTROL,
        }
    }
}

pub fn send<T: Message>(output: &mut impl Write, frame: &T, scratch: &mut [u8]) -> io::Result<()> {
    output.write_all(wire::encode(frame, scratch)?)?;
    output.flush()
}
