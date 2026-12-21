//! Versioned frames. Select the type from the pipe, never from the payload.
//! Reuse one scratch buffer per direction. Any error invalidates that pipe.
use super::{Action, Command, Transfer, Worker};
use serde::{Deserialize, Serialize};
use std::io::{self, Cursor, Read};

pub const CONTROL: usize = 64 * 1024;
pub const PROMPT: usize = 256 * 1024;
pub const TOKEN: usize = 8 * 1024;

#[derive(Serialize, Deserialize)]
enum Version<T> {
    V1(Direction, T),
}

#[derive(Serialize, Deserialize, PartialEq)]
pub enum Direction {
    Ui,
    Inference,
    Transfer,
    ToInference,
    ToUi,
    Binding,
    ModelAction,
    ModelStatus,
    ToTransfer,
    TransferHeaders,
    SearchResults,
}

pub trait Message: Serialize {
    const DIRECTION: Direction;
    const MAX: usize = CONTROL;
    fn valid(&self, size: usize) -> bool {
        size <= CONTROL
    }
}

impl Message for Action {
    const DIRECTION: Direction = Direction::Ui;
    const MAX: usize = PROMPT;
    fn valid(&self, size: usize) -> bool {
        matches!(self, Self::Send { .. }) || size <= CONTROL
    }
}
impl Message for Transfer {
    const DIRECTION: Direction = Direction::Transfer;
}
impl Message for Worker<'_> {
    const DIRECTION: Direction = Direction::Inference;
    fn valid(&self, size: usize) -> bool {
        match self {
            Self::Token { text, .. } => text.len() <= TOKEN,
            _ => size <= CONTROL,
        }
    }
}

impl Message for Command {
    const DIRECTION: Direction = Direction::ToInference;
    const MAX: usize = PROMPT;
    fn valid(&self, size: usize) -> bool {
        matches!(self, Self::Run { .. }) || size <= CONTROL
    }
}

pub fn read<'a, T: Message + Deserialize<'a>>(
    mut input: impl Read,
    scratch: &'a mut [u8],
) -> io::Result<T> {
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header) as usize;
    if size == 0 || size > T::MAX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let body = scratch.get_mut(..size).ok_or(io::ErrorKind::InvalidInput)?;
    input.read_exact(body)?;
    let Version::V1(direction, value) =
        serde_json::from_slice::<Version<T>>(body).map_err(|_| io::ErrorKind::InvalidData)?;
    if direction != T::DIRECTION || !value.valid(size) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(value)
}

/// Stage the entire frame before writing anything to the pipe.
pub fn encode<'a, T: Message>(value: &T, scratch: &'a mut [u8]) -> io::Result<&'a [u8]> {
    let (header, rest) = scratch
        .split_at_mut_checked(4)
        .ok_or(io::ErrorKind::InvalidInput)?;
    let limit = rest.len().min(T::MAX);
    let mut cursor = Cursor::new(&mut rest[..limit]);
    serde_json::to_writer(&mut cursor, &Version::V1(T::DIRECTION, value))
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    let size = u32::try_from(cursor.position()).map_err(|_| io::ErrorKind::InvalidInput)?;
    if !value.valid(size as usize) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    header.copy_from_slice(&size.to_be_bytes());
    Ok(&scratch[..4 + size as usize])
}
