use crate::{ModelId, files::Dir};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::{self, BufWriter, ErrorKind, Read, Write},
};

const SETTINGS: &str = "settings.json";
const MAX_CHATS: usize = 64;
const MAX_TURNS: usize = 128;
const MAX_TEXT: usize = 256 * 1024;
// Worst case JSON escaping is six bytes per byte, plus the bounded record headers.
const MAX_CHAT_FILE: u64 = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record<T> {
    version: u32,
    data: T,
}

fn load<T: DeserializeOwned>(file: File, limit: u64) -> io::Result<T> {
    let size = file.metadata()?.len();
    if size > limit {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(ErrorKind::InvalidData.into());
    }
    // Never forward serde's diagnostic, which can contain private input.
    let record: Record<T> = serde_json::from_slice(&bytes).map_err(|_| ErrorKind::InvalidData)?;
    if record.version != 1 {
        return Err(ErrorKind::Unsupported.into());
    }
    Ok(record.data)
}

fn store(dir: &Dir, name: &str, data: impl Serialize) -> io::Result<()> {
    dir.replace(name, |file| {
        let mut writer = BufWriter::new(file);
        serde_json::to_writer(&mut writer, &Record { version: 1, data })?;
        writer.flush()
    })
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub selected: ModelId,
    pub save_history: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            selected: ModelId::Medium,
            save_history: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ChatId(u128);

impl ChatId {
    fn filename(self) -> String {
        format!("{:032x}.json", self.0)
    }
}

/// Only displayable text from completed turns belongs here.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub user: String,
    pub answer: String,
}

#[derive(Default, Serialize)]
#[serde(transparent)]
pub struct Transcript {
    turns: Vec<Turn>,
    #[serde(skip)]
    bytes: usize,
}

impl Transcript {
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    pub fn push(&mut self, turn: Turn) -> io::Result<()> {
        let total = self
            .bytes
            .checked_add(turn.user.len())
            .and_then(|n| n.checked_add(turn.answer.len()))
            .ok_or(ErrorKind::InvalidData)?;
        if total > MAX_TEXT || self.turns.len() >= MAX_TURNS {
            return Err(ErrorKind::InvalidData.into());
        }
        self.turns.push(turn);
        self.bytes = total;
        Ok(())
    }
}

impl<'de> Deserialize<'de> for Transcript {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Turns;
        impl<'de> serde::de::Visitor<'de> for Turns {
            type Value = Transcript;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("bounded list of completed turns")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Transcript, A::Error> {
                let mut chat = Transcript::default();
                while let Some(turn) = seq.next_element()? {
                    chat.push(turn).map_err(serde::de::Error::custom)?;
                }
                Ok(chat)
            }
        }
        deserializer.deserialize_seq(Turns)
    }
}

pub struct State {
    config: Dir,
    chats: Dir,
    settings: Result<Settings, ErrorKind>,
}

impl State {
    pub(super) fn open(data: &File, config: &File) -> io::Result<Self> {
        let config = Dir::private(config, "private-v1")?;
        let chats = Dir::private(data, "chats")?;
        let settings = match config.read(SETTINGS) {
            Ok(file) => load(file, 4096).map_err(|e| e.kind()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(e.kind()),
        };
        Ok(Self {
            config,
            chats,
            settings,
        })
    }

    pub fn settings(&self) -> io::Result<Settings> {
        self.settings.map_err(Into::into)
    }

    pub fn set_settings(&mut self, value: Settings) -> io::Result<()> {
        self.settings()?;
        self.write_settings(value)
    }

    /// Only after explicit confirmation. Never overwrite unknown formats on startup.
    pub fn reset_settings(&mut self) -> io::Result<()> {
        self.write_settings(Settings::default())
    }

    fn write_settings(&mut self, value: Settings) -> io::Result<()> {
        if let Err(e) = store(&self.config, SETTINGS, value) {
            self.settings = Err(e.kind());
            return Err(e);
        }
        self.settings = Ok(value);
        Ok(())
    }

    fn require_opt_in(&self) -> io::Result<()> {
        if !self.settings()?.save_history {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }

    pub fn saved_chats(&self) -> io::Result<Vec<ChatId>> {
        self.require_opt_in()?;
        let mut ids = Vec::new();
        for entry in self.chats.entries()? {
            let entry = entry?;
            let name = entry
                .file_name()
                .to_str()
                .map_err(|_| ErrorKind::InvalidData)?;
            if matches!(name, "." | "..") {
                continue;
            }
            if ids.len() == MAX_CHATS {
                return Err(ErrorKind::InvalidData.into());
            }
            let hex = name
                .strip_suffix(".json")
                .filter(|s| s.len() == 32)
                .ok_or(ErrorKind::InvalidData)?;
            let id = ChatId(u128::from_str_radix(hex, 16).map_err(|_| ErrorKind::InvalidData)?);
            if name != id.filename() {
                return Err(ErrorKind::InvalidData.into());
            }
            self.chats.pin(name)?;
            ids.push(id);
        }
        Ok(ids)
    }

    pub fn load_chat(&self, id: ChatId) -> io::Result<Transcript> {
        self.require_opt_in()?;
        load(self.chats.read(&id.filename())?, MAX_CHAT_FILE)
    }

    pub fn create_chat(&mut self, chat: &Transcript) -> io::Result<ChatId> {
        if self.saved_chats()?.len() == MAX_CHATS {
            return Err(ErrorKind::StorageFull.into());
        }
        let mut bytes = [0; 16];
        if rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty())?
            != bytes.len()
        {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        let id = ChatId(u128::from_be_bytes(bytes));
        let name = id.filename();
        if self.chats.exists(&name)? {
            return Err(ErrorKind::AlreadyExists.into());
        }
        store(&self.chats, &name, chat)?;
        Ok(id)
    }

    pub fn update_chat(&mut self, id: ChatId, chat: &Transcript) -> io::Result<()> {
        self.require_opt_in()?;
        let name = id.filename();
        self.chats.pin(&name)?;
        store(&self.chats, &name, chat)
    }

    /// Turning saving off never implicitly erases existing chats.
    pub fn delete_chat(&mut self, id: ChatId) -> io::Result<()> {
        self.chats.delete(&id.filename())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, symlink},
    };

    fn turn(text: &str) -> Turn {
        Turn {
            user: text.into(),
            answer: "answer".into(),
        }
    }

    #[test]
    fn private_roots_and_one_writer() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let config = tempfile::tempdir()?;
        let open = || Store::at(data.path(), config.path());
        let store = open()?;
        assert!(open().is_err());
        drop(store);
        assert!(Store::at(&data.path().join("models/.."), config.path()).is_err());
        fs::remove_dir(data.path().join("models"))?;
        symlink(config.path(), data.path().join("models"))?;
        assert!(open().is_err());
        Ok(())
    }

    #[test]
    fn opt_in_restart_limits_and_deletion() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let config = tempfile::tempdir()?;
        let open = || Store::at(data.path(), config.path());
        let mut store = open()?;
        let (_, state) = store.parts();
        let mut chat = Transcript::default();
        chat.push(turn("session only"))?;
        assert!(state.create_chat(&chat).is_err());
        let chats = data.path().join("chats");
        assert_eq!(fs::read_dir(&chats)?.count(), 0);
        state.set_settings(Settings {
            selected: ModelId::Fast,
            save_history: true,
        })?;
        let mut saved = Transcript::default();
        saved.push(turn("saved"))?;
        let id = state.create_chat(&saved)?;
        saved.push(turn("second"))?;
        state.update_chat(id, &saved)?;
        assert!(saved.push(turn(&"x".repeat(MAX_TEXT))).is_err());
        let path = chats.join(id.filename());
        assert_eq!(chats.metadata()?.mode() & 0o777, 0o700);
        assert_eq!(path.metadata()?.mode() & 0o777, 0o600);
        assert!(!fs::read_to_string(&path)?.contains("session only"));
        drop(store);

        let mut store = open()?;
        let (_, state) = store.parts();
        assert_eq!(state.settings()?.selected, ModelId::Fast);
        assert!(state.saved_chats()? == [id]);
        assert_eq!(state.load_chat(id)?.turns()[1].user, "second");
        state.set_settings(Settings::default())?;
        drop(store);

        let mut store = open()?;
        let (_, state) = store.parts();
        assert!(state.load_chat(id).is_err());
        assert!(state.update_chat(id, &chat).is_err());
        state.delete_chat(id)?;
        assert_eq!(fs::read_dir(chats)?.count(), 0);
        Ok(())
    }

    #[test]
    fn corrupt_or_newer_preferences_fail_closed_until_reset() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        let config = tempfile::tempdir()?;
        let open = || Store::at(data.path(), config.path());
        open()?.state.reset_settings()?;
        let path = config.path().join("private-v1/settings.json");
        let future = fs::read_to_string(&path)?.replace("\"version\":1", "\"version\":2");
        for bad in ["private-marker", &future, &"x".repeat(4097)] {
            fs::write(&path, bad)?;
            let mut store = open()?;
            assert!(store.state.settings().is_err());
            assert!(store.state.set_settings(Settings::default()).is_err());
            assert!(store.state.create_chat(&Transcript::default()).is_err());
            assert_eq!(fs::read_to_string(&path)?, bad);
            store.state.reset_settings()?;
            assert!(!store.state.settings()?.save_history);
        }
        Ok(())
    }
}
