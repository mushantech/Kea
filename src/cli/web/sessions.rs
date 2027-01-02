//! Browser tabs select independent conversations. Only the original one
//! shares its live stream with a terminal that opened the browser.
use super::Live;
use kea::{
    agent::{
        Options,
        library::{self, Chat},
    },
    config::Config,
    error::{BUSY, INVALID, Result},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Edit {
    New {
        id: String,
        parent: Option<String>,
    },
    Fork {
        id: String,
        session: String,
        at: String,
    },
    Folder {
        id: String,
        path: PathBuf,
    },
    Rename {
        id: String,
        title: String,
    },
    Archive {
        id: String,
        archived: bool,
    },
}

struct Room {
    chat: Chat,
    live: Option<Live>,
}
impl Room {
    fn active(&mut self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.describe(&mut self.chat))
    }
}
type Index = BTreeMap<String, Room>;
pub(super) struct Sessions {
    home: Live,
    entries: Mutex<Index>,
}
impl Sessions {
    pub fn open(home: Live) -> Result<Self> {
        let profile = home.profile();
        let initial = library::reserve(profile, home.name(), home.options().workspace.as_deref())?;
        let mut rooms = BTreeMap::new();
        rooms.insert(
            initial.id.clone(),
            Room {
                chat: initial,
                live: Some(home.clone()),
            },
        );
        for id in profile.sessions()? {
            if id != home.name()
                && let Ok(chat) = library::describe(profile, &id)
                && chat.updated > 0
            {
                rooms.insert(id, Room { chat, live: None });
            }
        }
        Ok(Self {
            home,
            entries: Mutex::new(rooms),
        })
    }
    fn entries(&self) -> MutexGuard<'_, Index> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn list(&self) -> Value {
        let mut entries = self.entries();
        // Sessions can be created or relabeled by the agent or a second CLI.
        let profile = self.home.profile();
        for id in profile.sessions().unwrap_or_default() {
            if !entries.contains_key(&id)
                && let Ok(chat) = library::require(profile, &id)
            {
                entries.insert(id, Room { chat, live: None });
            }
        }
        let mut items = Vec::with_capacity(entries.len());
        for room in entries.values_mut() {
            let _ = room.chat.refresh(profile);
            let active = room.active();
            let mut entry = json!(room.chat);
            entry["active"] = json!(active);
            items.push(entry);
        }
        json!({"initial":self.home.name(),"items":items})
    }
    pub fn room(&self, name: &str) -> Result<Live> {
        let mut entries = self.entries();
        let entry = entries.get_mut(name).ok_or(INVALID)?;
        entry.chat.refresh(self.home.profile())?;
        if entry.chat.archived {
            return Err(library::ARCHIVED);
        }
        if let Some(live) = &entry.live {
            return Ok(live.clone());
        }
        let options = Options {
            session: Some(name.to_owned()),
            workspace: entry.chat.workspace.clone(),
            offline: self.home.options().offline,
            effort: self.home.options().effort,
            ..Default::default()
        };
        let live = Live::from_saved(self.home.profile().clone(), options)?;
        entry.live = Some(live.clone());
        Ok(live)
    }
    pub fn refresh_model(&self, model: &str) {
        for live in self.entries().values().filter_map(|e| e.live.as_ref()) {
            live.refresh_model(model)
        }
    }
    pub fn edit(&self, input: Edit) -> Result<String> {
        let mut entries = self.entries();
        let profile = self.home.profile();
        let chat = match input {
            Edit::Folder { id, path } => {
                let path = library::folder(profile, &path)?;
                for item in entries.values_mut() {
                    item.active();
                }
                if let Some(room) = entries
                    .values()
                    .filter(|r| !r.chat.archived && r.chat.workspace.as_ref() == Some(&path))
                    .max_by_key(|r| r.chat.updated)
                {
                    return Ok(room.chat.id.clone());
                }
                let key = library::chat_key(&id)?;
                library::reserve(profile, &key, Some(&path))?
            }
            Edit::New { id, parent } => library::create(profile, &id, parent.as_deref())?,
            Edit::Fork { id, session, at } => library::fork(profile, &id, &session, &at)?,
            Edit::Rename { id, title } => {
                Config::load(profile)?.check_prompt(&title)?;
                let room = entries.get_mut(&id).ok_or(INVALID)?;
                room.chat.edit(profile, Some(title), None)?;
                return Ok(id);
            }
            Edit::Archive { id, archived } => {
                let room = entries.get_mut(&id).ok_or(INVALID)?;
                if archived && room.active() {
                    return Err(BUSY);
                }
                room.chat.edit(profile, None, Some(archived))?;
                return Ok(id);
            }
        };
        if chat.archived {
            return Err(library::ARCHIVED);
        }
        let key = chat.id.clone();
        entries
            .entry(key.clone())
            .or_insert(Room { chat, live: None });
        Ok(key)
    }
    pub fn close(&self) -> Vec<Live> {
        let mut entries = self.entries();
        let rooms = entries
            .values_mut()
            .filter_map(|e| e.live.take())
            .collect::<Vec<_>>();
        for room in &rooms {
            room.close()
        }
        rooms
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use kea::{
        Profile,
        config::{Credential, Provider},
    };
    use std::fs;
    #[test]
    fn project_idempotency_and_session_permissions_survive_switches() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = Profile::at(&dir.path().join("profile"))?;
        Config::new(
            Provider::Chat,
            "http://127.0.0.1:1".into(),
            "fixture".into(),
            None,
            Credential::Local,
        )?
        .save(&profile)?;
        let root = Live::new(profile, Options::default())?;
        let sessions = Sessions::open(root.clone())?;
        let project = dir.path().join("project");
        fs::create_dir(&project)?;
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&project, &alias)?;
        let first = sessions.edit(Edit::Folder {
            id: "a".repeat(32),
            path: project.clone(),
        })?;
        assert_eq!(
            sessions.edit(Edit::Folder {
                id: "b".repeat(32),
                path: alias
            })?,
            first
        );
        sessions
            .room(&first)?
            .configure(Some(super::super::Access::Full), None)?;
        let stale = sessions
            .room(&first)?
            .start(
                "e".repeat(32),
                "stale".into(),
                super::super::Access::Sandbox,
            )
            .unwrap_err();
        assert!(stale.1.contains("Permissions changed"));
        assert_eq!(sessions.room(&first)?.subscribe().0["active"], Value::Null);
        let new = || Edit::New {
            id: "c".repeat(32),
            parent: Some(first.clone()),
        };
        let other = sessions.edit(new())?;
        assert_eq!(sessions.edit(new())?, other);
        assert_eq!(sessions.list()["items"].as_array().unwrap().len(), 3);
        let (state, _) = sessions.room(&other)?.subscribe();
        assert_eq!(state["access"], "sandbox");
        assert_eq!(state["workspace"], json!(project.canonicalize()?));
        assert_eq!(sessions.room(&first)?.subscribe().0["access"], "full");
        sessions.edit(Edit::Rename {
            id: first.clone(),
            title: "Design".into(),
        })?;
        sessions.edit(Edit::Archive {
            id: first.clone(),
            archived: true,
        })?;
        assert!(sessions.room(&first).is_err());
        let reopened = Sessions::open(root)?;
        assert!(reopened.room(&first).is_err());
        reopened.edit(Edit::Archive {
            id: first.clone(),
            archived: false,
        })?;
        fs::rename(&project, dir.path().join("moved"))?;
        let old = reopened.room(&first)?;
        assert_eq!(old.subscribe().0["access"], "sandbox");
        let missing = old
            .start("f".repeat(32), "old".into(), super::super::Access::Sandbox)
            .unwrap_err();
        assert!(missing.1.contains("folder unavailable"));
        assert!(!project.exists());
        assert!(
            reopened.list()["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["title"] == "Design" && r["id"] == first)
        );
        Ok(())
    }
}
