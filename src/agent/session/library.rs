//! Folder membership uses the journal's canonical project path. UI labels
//! and soft deletion are separate, so older CLIs can still read the journal.
use super::{
    DIFFERENT, Profile, Result, STORAGE, State, committed, project_path, read, storage, timeline,
    write,
};
use crate::error::{BUSY, INVALID, Problem};
use reqwest::StatusCode;
pub const ARCHIVED: Problem = Problem(
    StatusCode::CONFLICT,
    "This conversation is archived. Restore it from Archived before continuing.",
);
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Deserialize, Serialize)]
pub struct Fork {
    pub session: String,
    pub at: String,
    #[serde(default, rename = "partialContext")]
    pub partial_context: bool,
}

#[derive(Default, Deserialize, Serialize)]
struct Display {
    title: Option<String>,
    archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fork: Option<Fork>,
}

#[derive(Clone, Serialize)]
pub struct Chat {
    pub id: String,
    pub workspace: Option<PathBuf>,
    pub title: String,
    pub archived: bool,
    pub updated: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fork: Option<Fork>,
    #[serde(skip)]
    pub named: bool,
}

impl Chat {
    pub fn refresh(&mut self, profile: &Profile) -> Result<()> {
        let display = display(&profile.session(&self.id)?)?;
        self.archived = display.archived;
        if let Some(title) = display.title {
            self.named = true;
            self.title = title;
        }
        Ok(())
    }
    pub fn suggest(&mut self, text: &str) {
        if !self.named && !text.trim().is_empty() {
            self.title = text
                .split_whitespace()
                .take(64)
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(72)
                .collect();
        }
    }
    pub fn edit(
        &mut self,
        profile: &Profile,
        title: Option<String>,
        archive: Option<bool>,
    ) -> Result<()> {
        let dir = profile.session(&self.id)?;
        let meta = storage::private_dir(&dir.join("display"))?;
        let _lock = storage::lock(&meta)?;
        let mut value = display(&dir)?;
        if let Some(title) = title {
            let title = title.trim();
            storage::ensure(
                !title.is_empty()
                    && title.chars().count() <= 100
                    && !title.chars().any(char::is_control),
            )?;
            value.title = Some(title.into());
        }
        if let Some(archived) = archive {
            value.archived = archived;
        }
        storage::save(
            &meta.join("label.json"),
            &serde_json::to_vec(&value).map_err(|_| STORAGE)?,
        )?;
        if let Some(title) = value.title {
            self.title = title;
            self.named = true;
        }
        self.archived = value.archived;
        Ok(())
    }
}

fn display(dir: &Path) -> Result<Display> {
    let path = dir.join("display/label.json");
    if !path.try_exists()? {
        return Ok(Display::default());
    }
    serde_json::from_slice(&storage::read(&path, 4096)?).map_err(|_| STORAGE)
}

pub(super) fn archived(dir: &Path) -> Result<bool> {
    Ok(display(dir)?.archived)
}

pub fn require(profile: &Profile, id: &str) -> Result<Chat> {
    storage::ensure(storage::valid_name(id) && profile.path().join("sessions").join(id).is_dir())?;
    let chat = describe(profile, id)?;
    if chat.updated == 0 {
        return Err(INVALID);
    }
    Ok(chat)
}

pub fn describe(profile: &Profile, id: &str) -> Result<Chat> {
    let dir = profile.session(id)?;
    let path = dir.join("state.json");
    let state = read(&path)?;
    let display = display(&dir)?;
    let mut chat = Chat {
        id: id.into(),
        named: display.title.is_some(),
        title: display.title.unwrap_or_else(|| {
            if id == "default" || id.starts_with("project-") || id.starts_with("chat-") {
                "New chat".into()
            } else {
                id.into()
            }
        }),
        updated: path
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|v| v.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |t| t.as_millis() as u64),
        archived: display.archived,
        fork: display.fork,
        workspace: state.project.filter(|p| p != &dir.join("work")),
    };
    if let Some(request) = timeline::path(&state.entries)?
        .first()
        .and_then(|&i| state.entries[i]["request"].as_str())
    {
        chat.suggest(request);
    }
    Ok(chat)
}

/// Reserve a name without taking a running request's project lock. Saving
/// the ordinary empty journal keeps unsent chats and their folder on restart.
pub fn reserve(profile: &Profile, id: &str, folder: Option<&Path>) -> Result<Chat> {
    let dir = profile.session(id)?;
    let work = if let Some(folder) = folder {
        project_path(profile, folder, true)?
    } else {
        storage::private_dir(&dir.join("work"))?
    };
    let path = dir.join("state.json");
    if !path.try_exists()? {
        let _lock = storage::lock(&dir)?;
        if !path.try_exists()? {
            let empty = State {
                project: Some(work),
                ..State::default()
            };
            storage::save(&path, &serde_json::to_vec(&empty).map_err(|_| STORAGE)?)?;
        }
    }
    let chat = describe(profile, id)?;
    if chat.workspace.as_deref() != folder {
        return Err(DIFFERENT);
    }
    Ok(chat)
}

pub fn chat_key(id: &str) -> Result<String> {
    storage::ensure(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Ok(format!("chat-{id}"))
}

pub fn create(profile: &Profile, id: &str, parent: Option<&str>) -> Result<Chat> {
    let key = chat_key(id)?;
    let workspace = parent
        .map(|p| require(profile, p))
        .transpose()?
        .and_then(|c| c.workspace);
    let chat = reserve(profile, &key, workspace.as_deref())?;
    storage::ensure(chat.fork.is_none() && !chat.archived)?;
    Ok(chat)
}

/// Copy a committed prefix and its checkpoint, never a concatenated prompt.
/// The state file is the commit marker. An interrupted creation is retryable.
pub fn fork(profile: &Profile, id: &str, source: &str, at: &str) -> Result<Chat> {
    let key = chat_key(id)?;
    storage::ensure(key != source)?;
    let dir = profile.session(&key)?;
    let _guard = storage::lock(&dir)?;
    let dest = dir.join("state.json");
    if dest.try_exists()? {
        let existing = describe(profile, &key)?;
        storage::ensure(
            !existing.archived
                && existing
                    .fork
                    .as_ref()
                    .is_some_and(|f| f.session == source && f.at == at),
        )?;
        return Ok(existing);
    }
    let parent = require(profile, source)?;
    if parent.archived {
        return Err(ARCHIVED);
    }
    let mut state = committed(profile, source)?;
    state.link_memory()?;
    let index = state
        .entries
        .iter()
        .position(|e| e["id"] == at)
        .ok_or(INVALID)?;
    if state.entries[index]["status"] == "running" {
        return Err(BUSY);
    }
    let (memory, partial_context) = state.at(index + 1)?;
    state.entries.truncate(index + 1);
    state.memory = memory;
    state.anchor();
    state.project = Some(if let Some(path) = parent.workspace {
        path
    } else {
        storage::private_dir(&dir.join("work"))?
    });
    let label = Display {
        title: Some(
            format!("Fork · {}", parent.title)
                .chars()
                .take(100)
                .collect(),
        ),
        archived: false,
        fork: Some(Fork {
            session: source.to_owned(),
            at: at.to_owned(),
            partial_context,
        }),
    };
    let meta = storage::private_dir(&dir.join("display"))?;
    storage::save(
        &meta.join("label.json"),
        &serde_json::to_vec(&label).map_err(|_| STORAGE)?,
    )?;
    write(&dest, &state)?;
    describe(profile, &key)
}

/// Resolve against the binding from the live session, never a root provided
/// by a page. A private conversation exposes its work tree, not its journal.
pub fn open_file(
    profile: &Profile,
    id: &str,
    bound: Option<&Path>,
    name: &str,
) -> Result<std::fs::File> {
    checked_file(profile, id, bound, name).map(|(_, file)| file)
}

/// The local host can ask the OS to select the already validated file.
/// Keep the descriptor open while dispatching. Never return this absolute
/// path to the editable page or permit the page to pick a different root.
pub fn checked_file(
    profile: &Profile,
    id: &str,
    bound: Option<&Path>,
    name: &str,
) -> Result<(PathBuf, std::fs::File)> {
    let root = match bound {
        Some(path) => {
            let work = folder(profile, path)?;
            storage::ensure(work == path)?;
            work
        }
        None => profile.session(id)?.join("work"),
    };
    let name = name.trim_start_matches("./");
    storage::ensure(!name.split('/').next().unwrap_or_default().contains(':'))?;
    let file = storage::open_relative(&root, name)?;
    let path = root.join(name);
    Ok((path, file))
}

pub fn folder(profile: &Profile, path: &Path) -> Result<PathBuf> {
    storage::ensure(path.is_absolute())?;
    project_path(profile, path, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn chat_files_use_the_bound_root_and_checked_descriptor() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let parent = tmp.path().canonicalize()?;
        let profile = Profile::at(&parent.join("profile"))?;
        let project = parent.join("project");
        let private = profile.session("mine")?.join("work");
        for (root, content) in [(&project, "shared"), (&private, "personal")] {
            fs::create_dir_all(root.join("图 表"))?;
            fs::write(root.join("图 表/data.csv"), content)?;
        }
        let lookup = |p| open_file(&profile, "mine", Some(&project), p);
        let held = lookup("./图 表/data.csv")?;
        fs::rename(project.join("图 表"), project.join("old"))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&private, project.join("图 表"))?;
        fs::write(project.join(".env"), "fixture")?;
        fs::hard_link(private.join("图 表/data.csv"), project.join("linked.csv"))?;
        for name in [
            "../other",
            "/etc/passwd",
            "file:///a",
            "./../b",
            "old/../.env",
            ".env",
            "old",
            "old//data.csv",
            "图 表/图 表/data.csv",
            "linked.csv",
            "old\\data.csv",
        ] {
            assert!(lookup(name).is_err(), "{name}");
        }
        fs::remove_file(project.join("linked.csv"))?;
        assert_eq!(std::io::read_to_string(held)?, "shared");
        assert_eq!(
            std::io::read_to_string(open_file(&profile, "mine", None, "图 表/data.csv")?)?,
            "personal"
        );
        assert!(open_file(&profile, "mine", None, "../state.json").is_err());
        assert!(open_file(&profile, "mine", Some(profile.path()), "config.json").is_err());
        Ok(())
    }

    #[test]
    fn legacy_chat_titles_and_archive_roundtrip_leave_history_untouched() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let profile = Profile::at(&tmp.path().join("profile"))?;
        let dir = profile.session("old")?;
        let work = storage::private_dir(&dir.join("work"))?;
        let legacy = serde_json::json!({"project":work,"memory":[],"entries":[
            {"request":"  Review\n  tests  ", "answer":"done", "status":"answered"}
        ]})
        .to_string();
        storage::save(&dir.join("state.json"), legacy.as_bytes())?;
        let mut chat = describe(&profile, "old")?;
        assert!(chat.workspace.is_none());
        assert_eq!(chat.title, "Review tests");
        chat.edit(&profile, Some("我的对话".into()), None)?;
        chat.edit(&profile, None, Some(true))?;
        let mut restored = describe(&profile, "old")?;
        assert!(restored.archived);
        assert_eq!(restored.title, "我的对话");
        restored.edit(&profile, None, Some(false))?;
        assert!(!describe(&profile, "old")?.archived);
        assert_eq!(fs::read_to_string(dir.join("state.json"))?, legacy);
        Ok(())
    }
}
