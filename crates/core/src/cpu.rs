//! Bounded text-only inference protocol. Model identity travels separately from text.
use super::{
    Command, Id, Model, downloads, search,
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
    pub vulkan: bool,
    pub query: bool,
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
        if self.query && (!matches!(self.command, Command::Run { .. }) || !self.history.is_empty())
        {
            return false;
        }
        if self.vulkan && !matches!(self.command, Command::Load { .. }) {
            return false;
        }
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
    Background(Id, bool),
    Models(downloads::Request),
    Search(Id, u64, search::Spec),
    CancelSearch(u64),
}
impl Message for Client {
    const DIRECTION: Direction = Direction::Ui;
    const MAX: usize = wire::PROMPT;
    fn valid(&self, size: usize) -> bool {
        match self {
            Self::Cpu(request) => request.valid(size),
            Self::Search(_, _, spec) => size <= 2048 - 4 && spec.valid(),
            Self::CancelSearch(_) | Self::Background(..) | Self::Models(_) => {
                size <= downloads::FRAME - 4
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct ToWorker(pub Request);
impl Message for ToWorker {
    const DIRECTION: Direction = Direction::ToInference;
    const MAX: usize = wire::PROMPT;
    fn valid(&self, size: usize) -> bool {
        !self.0.vulkan && self.0.valid(size)
    }
}

/// Only the supervisor can request a reduced retry on a new pipe.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Attempt {
    Cpu,
    Vulkan,
    Reduced(u32),
}

impl Attempt {
    pub fn limit(self) -> u32 {
        match self {
            Self::Cpu => 0,
            Self::Vulkan => 257,
            Self::Reduced(n) => n,
        }
    }

    pub fn fallback(self, planned: Option<u32>) -> Option<Self> {
        match (self, planned) {
            (Self::Cpu, _) => None,
            (Self::Vulkan, Some(n @ 2..=257)) => Some(Self::Reduced(n / 2)),
            _ => Some(Self::Cpu),
        }
    }
}

impl Message for Attempt {
    const DIRECTION: Direction = Direction::ToInference;
    fn valid(&self, _: usize) -> bool {
        !matches!(self, Self::Reduced(n) if !(1..=128).contains(n))
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub gpu_layers: u32,
    pub layers: u32,
    pub context: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finish {
    Complete,
    Stopped,
    TooLong,
    Limit,
    InvalidText,
}

/// Only fixed categories and aggregate byte counts cross the worker boundary.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum LoadError {
    Verification,
    Mount,
    Cpu,
    Device,
    Counters,
    Memory { required: u64, budget: u64 },
    Model,
    Context,
    Allocation,
    Timeout,
    ReplyTimeout,
    Worker,
}

/// Aggregate worker timings only. No text or token IDs.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    pub input: u32,
    pub reused: u32,
    pub generated: u32,
    pub first_us: u64,
    pub decode_us: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Reply<S = String> {
    Planned(u32),
    LoadFailed(LoadError),
    Ready(Placement),
    Trimmed(Id),
    Text(Id, S),
    Done(Id, Finish, Timing),
}
impl<S: Serialize + AsRef<str>> Message for Reply<S> {
    const DIRECTION: Direction = Direction::Inference;
    fn valid(&self, _: usize) -> bool {
        match self {
            Self::Planned(n) => *n <= 257,
            Self::Done(_, _, t) => {
                t.input <= 8192
                    && t.reused <= t.input
                    && t.generated <= 4096
                    && t.first_us <= 660_000_000
                    && t.decode_us <= 660_000_000
            }
            Self::Ready(p) => {
                (2..=257).contains(&p.layers)
                    && p.gpu_layers <= p.layers
                    && (512..=8192).contains(&p.context)
            }
            Self::Text(_, text) => !text.as_ref().is_empty() && text.as_ref().len() <= wire::TOKEN,
            _ => true,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Notice<S = String> {
    Npu(Model),
    Inventory(downloads::Status),
    Search(u64, search::Outcome),
    Worker(Id, Reply<S>),
    IdleExpired(Id),
    ExitUnconfirmed(Id),
    Exited(Id, Option<LoadError>),
}
impl<S: Serialize + AsRef<str>> Message for Notice<S> {
    const DIRECTION: Direction = Direction::ToUi;
    fn valid(&self, size: usize) -> bool {
        match self {
            Self::Npu(model) => matches!(model, Model::Fast | Model::Medium),
            Self::Worker(_, Reply::Planned(_) | Reply::LoadFailed(_)) => false,
            Self::Worker(_, reply) => reply.valid(size),
            Self::Search(_, result) => search::valid_outcome(result),
            Self::Inventory(_) => size <= downloads::FRAME - 4,
            _ => size <= wire::CONTROL,
        }
    }
}

pub fn send<T: Message>(output: &mut impl Write, frame: &T, scratch: &mut [u8]) -> io::Result<()> {
    output.write_all(wire::encode(frame, scratch)?)?;
    output.flush()
}

#[test]
fn gpu_load_retries_are_bounded() {
    use Attempt::*;
    assert_eq!(Vulkan.fallback(None), Some(Cpu)); // no usable device
    assert_eq!(Vulkan.fallback(Some(1)), Some(Cpu));
    assert_eq!(Vulkan.fallback(Some(25)), Some(Reduced(12)));
    assert_eq!(Reduced(12).fallback(Some(10)), Some(Cpu));
    assert_eq!(Cpu.fallback(Some(0)), None);
}
