//! For downloads the UI selects a pin, never a URL, filename or expected size.
use crate::{
    Model,
    wire::{Direction, Message},
};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};

pub const MODELS: [Model; 4] = [Model::Fast, Model::Search, Model::Medium, Model::Large];

/// Every frame must fit in one atomic Linux pipe write, including its prefix.
pub const FRAME: usize = 1024;
pub const JOB_FRAME: usize = 4096;

pub fn send(mut target: impl Write, message: &impl Message) -> io::Result<()> {
    let mut buffer = [0; FRAME];
    let bytes = crate::wire::encode(message, &mut buffer)?;
    target.write_all(bytes)?;
    target.flush()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Request {
    Download {
        revision: u64,
        model: Model,
        offset: u64,
    },
    Cancel {
        revision: u64,
    },
    Delete {
        revision: u64,
        model: Model,
    },
    Lock(bool),
}
impl Message for Request {
    const DIRECTION: Direction = Direction::ModelAction;
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Local {
    #[default]
    Absent,
    Partial(u64),
    Present,
    Verified,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Problem {
    Offline,
    Cancelled,
    DiskFull,
    Storage,
    Integrity,
    Helper,
    Download(Failure),
    Network,
    Timeout,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub model: Model,
    pub received: u64,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub revision: u64,
    pub permitted: bool,
    pub files: [Local; 4],
    pub sizes: [u64; 4],
    pub active: Option<Progress>,
    pub problem: Option<Problem>,
}
impl Message for Status {
    const DIRECTION: Direction = Direction::ModelStatus;
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub model: Model,
    pub offset: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Operation {
    Download(Download),
    Search(crate::Id, crate::search::Spec),
    // Supervisor to a fresh transfer worker only. No UI or inference variant.
    Read(crate::Id, crate::search::Targets),
}
impl Message for Operation {
    const DIRECTION: Direction = Direction::ToTransfer;
    const MAX: usize = JOB_FRAME - 4;
}

/// The supervisor compares strong validators locally. Never forward a saved
/// validator, file contents, or credentials to a fresh helper.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Headers {
    pub etag: Option<String>,
}

/// Only these fixed names may be shown when a download fails.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum DownloadHost {
    Hub,
    Delivery,
}

impl DownloadHost {
    pub const fn domain(self) -> &'static str {
        match self {
            Self::Hub => "huggingface.co",
            Self::Delivery => "us.aws.cdn.hf.co",
        }
    }
}

/// Keep remote text, signed URLs and OS diagnostics out of the control plane.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Failure {
    Dns(DownloadHost),
    Blocked(DownloadHost),
    Connect,
    Tls,
    Http(u16),
    Redirect,
    Response,
    Timeout,
}

/// Exactly one bounded frame before the model bytes. A failure has no body.
#[derive(Serialize, Deserialize)]
pub struct DownloadReply(pub Result<Headers, Failure>);
impl Message for DownloadReply {
    const MAX: usize = FRAME - 4;
    const DIRECTION: Direction = Direction::TransferHeaders;
}
