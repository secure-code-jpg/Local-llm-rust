#![forbid(unsafe_code)]
//! Supervisor-owned storage. No network, inference or UI dependencies.
pub use local_llm_core::Model as ModelId;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Thinking {
    Off,
    On,
    ModelDefault,
}

pub struct Artifact {
    pub name: &'static str,
    pub upstream: &'static str,
    pub repository: &'static str,
    pub filename: &'static str,
    pub revision: &'static str,
    pub bytes: u64,
    pub sha256: [u8; 32],
    pub context_tokens: u32,
    pub max_new_tokens: u32,
    pub thinking: Thinking,
}

static CATALOG: [Artifact; 4] = include!(concat!(env!("OUT_DIR"), "/models.rs"));

fn index(id: ModelId) -> usize {
    match id {
        ModelId::Fast => 0,
        ModelId::Search => 1,
        ModelId::Medium => 2,
        ModelId::Large => 3,
    }
}

pub fn artifact(id: ModelId) -> &'static Artifact {
    &CATALOG[index(id)]
}

mod files;
pub use files::open_storage;
mod models;
mod state;

pub use models::{Binding, Handoff, Models, Staged, verified_npu_model};
pub use state::{ChatId, Settings, State, Transcript, Turn};

use std::{env, fs::File, io, path::Path};

pub struct Store {
    models: Models,
    state: State,
    _data_lock: File,
    _config_lock: File,
}

impl Store {
    /// Use the app-private roots provided by Flatpak. No host or relative fallback.
    pub fn open() -> io::Result<Self> {
        let data = env::var_os("XDG_DATA_HOME").ok_or(io::ErrorKind::NotFound)?;
        let config = env::var_os("XDG_CONFIG_HOME").ok_or(io::ErrorKind::NotFound)?;
        Self::at(data.as_ref(), config.as_ref())
    }

    fn at(data: &Path, config: &Path) -> io::Result<Self> {
        let data = files::root(data)?;
        let config = files::root(config)?;
        Ok(Self {
            models: Models::open(&data)?,
            state: State::open(&data, &config)?,
            _data_lock: data,
            _config_lock: config,
        })
    }

    pub fn parts(&mut self) -> (&mut Models, &mut State) {
        (&mut self.models, &mut self.state)
    }
}
