//! The journal is private to the host. The model can edit its working memory
//! without rewriting what the user sent or what actually happened.
pub mod library;
mod retained;
#[cfg(test)]
mod revisions;
mod timeline;
pub use retained::{ContextChange, checkpoint, set_context, working_context};
pub(super) mod tool;
use super::{context::Memory, feed::Feed};
use crate::{
    Profile,
    error::{BUSY, INVALID, LARGE, Problem, Result, STORAGE},
    runtime, storage,
};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub use timeline::{Revision, STALE};

const DIFFERENT: Problem = Problem(
    StatusCode::CONFLICT,
    "This session belongs to another directory. Pass the original --workspace or choose a new --session.",
);
const RESERVED: Problem = Problem(
    StatusCode::BAD_REQUEST,
    "Choose a dedicated project outside the agent's state, home and runtime directories.",
);
pub(super) const MAX_STATE: u64 = 128 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    project: Option<PathBuf>,
    memory: Vec<Memory>,
    entries: Vec<Value>,
}
fn read(path: &Path) -> Result<State> {
    if !path.try_exists()? {
        return Ok(State::default());
    }
    let mut state: State =
        serde_json::from_slice(&storage::read(path, MAX_STATE)?).map_err(|_| STORAGE)?;
    state.normalize()?;
    if let Some(last) = state.entries.last_mut() {
        super::steering::restore(path, last)?;
    }
    Ok(state)
}
fn write(path: &Path, state: &State) -> Result<()> {
    let bytes = serde_json::to_vec(state).map_err(|_| STORAGE)?;
    if bytes.len() as u64 > MAX_STATE {
        return Err(LARGE);
    }
    storage::save(path, &bytes)
}
pub(super) struct Session {
    _lock: storage::Lock,
    project_lock: PathBuf,
    path: PathBuf,
    state: State,
    revision_prior: Option<Vec<Memory>>,
    pub work: PathBuf,
}
fn committed(profile: &Profile, name: &str) -> Result<State> {
    let dir = profile.session(name)?;
    let mut state = read(&dir.join("state.json"))?;
    if let Some(last) = state.entries.last_mut()
        && last["status"] == "running"
    {
        match storage::lock(&dir) {
            Ok(_lock) => {
                state = read(&dir.join("state.json"))?;
                if let Some(last) = state.entries.last_mut()
                    && last["status"] == "running"
                {
                    last["status"] = json!("interrupted")
                }
            }
            Err(e) if e == BUSY => (),
            Err(e) => return Err(e),
        }
    }
    Ok(state)
}

fn transcript(profile: &Profile, name: &str, original: bool) -> Result<Value> {
    let mut state = committed(profile, name)?;
    let path = timeline::path(&state.entries)?;
    let mut out = json!({"session":name,"workspace":state.project});
    if original {
        out["path"] = json!(
            path.iter()
                .map(|&i| &state.entries[i]["id"])
                .collect::<Vec<_>>()
        );
    } else {
        state.entries = path.into_iter().map(|i| state.entries[i].take()).collect();
    }
    for entry in &mut state.entries {
        if let Some(row) = entry.as_object_mut() {
            row.remove("_memory");
            row.remove("_resume");
            if let Some(Value::Array(edits)) = row.remove("_edits") {
                row.insert(
                    "contextChanges".into(),
                    Value::Array(
                        edits
                            .into_iter()
                            .map(|mut value| value["receipt"].take())
                            .collect(),
                    ),
                );
            }
        }
    }
    out["history"] = Value::Array(state.entries);
    Ok(out)
}

/// Immutable submission order, including superseded replies and tool events.
pub fn history(profile: &Profile, name: &str) -> Result<Value> {
    transcript(profile, name, true)
}
/// The branch that the user is continuing, including any failed requests.
pub fn conversation(profile: &Profile, name: &str) -> Result<Value> {
    transcript(profile, name, false)
}
pub fn session_name(requested: Option<&str>, workspace: Option<&Path>) -> Result<String> {
    if let Some(name) = requested {
        storage::ensure(storage::valid_name(name))?;
        return Ok(name.to_owned());
    }
    if let Some(work) = workspace {
        let path = work.canonicalize()?;
        return Ok(format!(
            "project-{}",
            &storage::hash(path.as_os_str().as_encoded_bytes())[..16]
        ));
    }
    Ok("default".into())
}
// Bind the folder once. Each session has an exclusive journal writer.
// Chats sharing this project only contend while a tool uses shared files.
fn project_path(profile: &Profile, project: &Path, full_access: bool) -> Result<PathBuf> {
    let work = project.canonicalize().map_err(|_| RESERVED)?;
    if !work.is_dir()
        || work.starts_with(profile.path())
        || (!full_access
            && (profile.path().starts_with(&work)
                || runtime::overlaps(&work)
                || std::env::home_dir().is_some_and(|home| {
                    #[cfg(windows)]
                    let home = home.canonicalize().unwrap_or(home);
                    home.starts_with(&work)
                        || [".ssh", ".gnupg", ".aws", ".config"]
                            .iter()
                            .any(|p| work.starts_with(home.join(p)))
                })))
    {
        return Err(RESERVED);
    }
    Ok(work)
}

impl Session {
    #[cfg(test)]
    pub fn open(profile: &Profile, name: &str, project: Option<&Path>) -> Result<Self> {
        Self::open_with_access(profile, name, project, false)
    }
    pub fn open_with_access(
        profile: &Profile,
        name: &str,
        project: Option<&Path>,
        full_access: bool,
    ) -> Result<Self> {
        let dir = profile.session(name)?;
        let lock = storage::lock(&dir)?;
        let path = dir.join("state.json");
        let mut state = read(&path)?;
        if library::archived(&dir)? {
            return Err(library::ARCHIVED);
        }
        state.link_memory()?;
        let work = if let Some(project) = project {
            project_path(profile, project, full_access)?
        } else {
            storage::private_dir(&dir.join("work"))?
        };
        if state.project.as_ref().is_some_and(|before| before != &work) {
            return Err(DIFFERENT);
        }
        state.project = Some(work.clone());
        let locks = storage::private_dir(&profile.root.join("projects"))?;
        let key = storage::hash(work.as_os_str().as_encoded_bytes());
        let project_lock = storage::private_dir(&locks.join(key))?;
        Ok(Self {
            _lock: lock,
            project_lock,
            path,
            state,
            revision_prior: None,
            work,
        })
    }
    pub async fn lock_project(&self, feed: &Feed<'_>) -> Result<storage::Lock> {
        let mut waiting = false;
        loop {
            match storage::lock(&self.project_lock) {
                Err(e) if e == BUSY => {
                    if !waiting {
                        feed.emit(json!({"kind":"projectWait"}));
                        waiting = true;
                    }
                    // The normal cancellation path can interrupt this wait.
                    tokio::time::sleep(std::time::Duration::from_millis(75)).await;
                }
                result => return result,
            }
        }
    }
    fn save(&self) -> Result<()> {
        write(&self.path, &self.state)
    }
    pub fn partial(&self) -> bool {
        self.state
            .entries
            .last()
            .is_some_and(|e| e["partialContext"] == true)
    }
    pub fn prior(&self) -> &[Memory] {
        self.revision_prior.as_deref().unwrap_or(&self.state.memory)
    }
    // One atomic write. The original journal and the bounded working state
    // have different readers. A resume never reads the event journal.
    pub fn checkpoint(
        &mut self,
        evidence: &std::collections::VecDeque<Value>,
        resume: &Value,
        events: Value,
    ) -> Result<()> {
        let last = self.state.entries.last_mut().ok_or(INVALID)?;
        last["events"] = events;
        last["progress"] = json!(evidence);
        last["_resume"] = resume.clone();
        self.save()
    }
    pub fn progress(&self) -> Option<(&Value, &Value)> {
        let last = self.state.entries.last()?;
        Some((last.get("progress")?, &last["_resume"]))
    }
    pub fn start(
        &mut self,
        id: &str,
        goal: &str,
        model: &str,
        feed: &Feed<'_>,
        revision: Option<&Revision>,
        options: &super::Options,
    ) -> Result<()> {
        storage::ensure(
            id.len() == 32
                && id.bytes().all(|c| c.is_ascii_hexdigit())
                && !self.state.entries.iter().any(|e| e["id"] == id),
        )?;
        let resume = if let Some(previous) = &options.resume {
            let last = self.state.entries.last().ok_or(STALE)?;
            if revision.is_some()
                || options.work != super::Work::Persistent
                || last["id"] != *previous
                || last["work"] != "persistent"
                || super::effective_request(last)? != goal
                || !last["replaces"].is_null()
                || !matches!(
                    last["status"].as_str(),
                    Some("failed" | "running" | "interrupted")
                ) && !matches!(
                    last["stats"]["outcome"].as_str(),
                    Some("blocked" | "paused" | "unverified")
                )
            {
                return Err(STALE);
            }
            Some((last["progress"].clone(), last["_resume"].clone()))
        } else {
            None
        };
        // Only the latest attempt is resumable. Never keep a second working
        // copy on a historical branch or an unrelated new request.
        if let Some(last) = self.state.entries.last_mut().and_then(Value::as_object_mut) {
            last.remove("_resume");
        }
        if let Some(last) = self.state.entries.last_mut()
            && last["status"] == "running"
        {
            last["status"] = json!("interrupted");
            feed.emit(json!({"kind":"interrupted","id":last["id"]}));
        }
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| STORAGE)?
            .as_secs();
        self.state.anchor();
        let mut entry = json!({"id":id,"at":at,"model":model,"request":goal,"status":"running","work":options.work,"effort":options.effort});
        entry["access"] = json!(if options.approve {
            "approve"
        } else if options.full_access {
            "full"
        } else if options.offline {
            "offline"
        } else {
            "sandbox"
        });
        if let Some((progress, working)) = resume {
            entry["_resume"] = working;
            entry["resumes"] = json!(options.resume);
            entry["progress"] = progress;
        }
        if let Some(revision) = revision {
            let (prior, partial) = self.state.before_revision(revision)?;
            self.revision_prior = Some(prior);
            entry["replaces"] = json!(revision.at);
            entry["base"] = json!(revision.head);
            if partial {
                entry["partialContext"] = json!(true);
            }
        }
        self.state.entries.push(entry);
        self.save()?;
        options.steering.start(&self.path, id);
        Ok(())
    }
    pub fn finish(
        &mut self,
        result: &Result<super::task::Completion>,
        feed: &Feed<'_>,
    ) -> Result<()> {
        let last = self.state.entries.last_mut().ok_or(INVALID)?;
        last["events"] = Value::Array(feed.history());
        match result {
            Ok(completion) => {
                if !matches!(
                    completion.event["outcome"].as_str(),
                    Some("blocked" | "paused" | "unverified")
                ) {
                    last.as_object_mut().ok_or(INVALID)?.remove("_resume");
                }
                last["status"] = json!("answered");
                last["answer"] = json!(completion.answer);
                last["stats"] = completion.event.clone();
                let mut memory = completion.memory.clone();
                if let Some(Memory::Exchange { source, .. }) = memory.last_mut() {
                    *source = last["id"].as_str().map(str::to_owned);
                }
                let delta = timeline::delta(&self.state.memory, &memory, &self.state.entries);
                self.state.entries.last_mut().ok_or(INVALID)?["_memory"] = delta;
                self.state.memory = memory;
            }
            Err(e) => {
                last["status"] = json!("failed");
                last["message"] = json!(e.1);
            }
        }
        self.save()?;
        super::steering::retire(&self.path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_binding_lock_and_recovery() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let profile = Profile::at(&tmp.path().join("state"))?;
        let project = tmp.path().join("project");
        std::fs::create_dir(&project)?;
        let mut session = Session::open(&profile, "one", Some(&project))?;
        let feed = Feed::new();
        let id = storage::new_id()?;
        session.start(&id, "first", "fixture", &feed, None, &Default::default())?;
        let other = Session::open(&profile, "two", Some(&project))?;
        assert_eq!(
            Session::open(&profile, "one", Some(&project)).err(),
            Some(BUSY)
        );
        let guard = storage::lock(&session.project_lock)?;
        assert_eq!(storage::lock(&other.project_lock).err(), Some(BUSY));
        drop(guard);
        drop(other);
        assert!(Session::open(&profile, "../x", None).is_err());
        assert!(Session::open(&profile, "two", Some(tmp.path())).is_err());
        drop(session);
        assert_eq!(
            history(&profile, "one")?["history"][0]["status"],
            "interrupted"
        );
        assert_eq!(Session::open(&profile, "one", None).err(), Some(DIFFERENT));
        let mut session = Session::open(&profile, "one", Some(&project))?;
        assert_eq!(
            session.start(&id, "first", "fixture", &feed, None, &Default::default()),
            Err(INVALID)
        );
        assert_eq!(history(&profile, "one")?["history"][0]["id"], id);
        session.start(
            &storage::new_id()?,
            "second",
            "fixture",
            &feed,
            None,
            &Default::default(),
        )?;
        assert_eq!(feed.history()[0]["kind"], "interrupted");
        assert!(session.prior().is_empty());
        session.finish(
            &Ok(crate::agent::task::Completion {
                answer: "answer".into(),
                memory: vec![],
                event: json!({"kind":"completed"}),
            }),
            &feed,
        )?;
        let items = history(&profile, "one")?;
        assert_eq!(items["history"][0]["request"], "first");
        assert_eq!(items["history"][1]["answer"], "answer");
        Ok(())
    }
}
