//! The built-in Rust policy is also the first editable checkout. Only the
//! host can authorize actions, score a candidate and activate a revision.
mod builtin;
mod history;
mod policy;
pub(super) use builtin::runtime::BASE_COMPACTION;
pub(super) use policy::Runtime;
mod runner;
#[cfg(test)]
mod tests;
mod trial;

use super::{
    Workspace,
    workspace::{read_text, scan},
};
use crate::{
    error::{INVALID, Result, STORAGE},
    storage::{Fields, ensure},
};
use history::History;
use runner::{Program, Trial};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};

// Bound active per-request trial work. A previous example can rotate out
// only after the new method has been checked against it one last time.
const ACTIVE_CASES: usize = 64;
const ADAPTER: &str = include_str!("builtin/runtime.rs");

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Case {
    input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state: Option<builtin::runtime::Frame>,
    expected: String,
    #[serde(default)]
    holdout: bool,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Method {
    files: Fields,
    cases: Vec<Case>,
    reason: String,
    evidence: Value,
}

fn valid_modules(files: &Fields) -> bool {
    files.contains_key("main.rs")
        && files.len() <= 64
        && files.values().map(String::len).sum::<usize>() <= 128 * 1024
        && files.iter().all(|(name, src)| {
            name.len() <= 100
                && name.strip_suffix(".rs").is_some_and(|n| {
                    !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                && !src.contains('\0')
                && !src.contains("-----BEGIN PRIVATE KEY-----")
        })
}
fn sources(dir: &Path) -> Trial<Fields> {
    let mut files = Fields::new();
    scan(dir, Some(&mut files), false).map_err(
        |_| "Keep plain source files in the method directory and write binaries to $KEA_SCRATCH.",
    )?;
    files.retain(|n, _| n.ends_with(".rs"));
    if !valid_modules(&files) {
        return Err("Use main.rs and small root-level Rust modules.".into());
    }
    Ok(files)
}
impl Method {
    fn uses_runtime(&self) -> bool {
        self.cases.iter().any(|c| c.state.is_some())
    }
    fn uses_advice(&self) -> bool {
        self.cases.iter().any(|c| c.state.is_none())
    }
    fn program(&self) -> Trial<Option<Program>> {
        if self.files.is_empty() {
            return Ok(None);
        }
        Program::build(&self.files, false).map(Some)
    }
    fn valid(&self) -> bool {
        let mut unique = std::collections::BTreeSet::new();
        self.reason.len() <= 512
            && self.cases.len() <= ACTIVE_CASES
            && self.cases.iter().all(|c| {
                !c.input.is_empty()
                    && unique.insert((&c.input, &c.state))
                    && c.valid_plan()
                    && [&c.input, &c.expected].iter().all(|s| {
                        s.len() <= 1024
                            && s.trim() == s.as_str()
                            && !s.chars().any(char::is_control)
                    })
            })
            && (valid_modules(&self.files) || self.files.is_empty() && self.cases.is_empty())
    }
    fn candidate(&self, path: &Path, reason: String) -> Trial<Self> {
        let files = sources(path)?;
        let raw = read_text(&path.join("cases.json"), 160 * 1024)
            .map_err(|_| "Create cases.json first.")?;
        let mut cases: Vec<Case> =
            serde_json::from_str(&raw).map_err(|_| "Check cases.json against README.md.")?;
        if cases.is_empty() || cases.len() > self.cases.len() + ACTIVE_CASES {
            return Err("Supply up to 64 new examples alongside the active cases.".into());
        }
        let mut inputs = std::collections::BTreeSet::new();
        for case in &cases {
            if !inputs.insert((&case.input, &case.state))
                || self.cases.iter().any(|prior| {
                    prior.input == case.input && prior.state == case.state && prior != case
                })
            {
                return Err(
                    "Use unique input/state pairs. Do not relabel a case or change its split."
                        .into(),
                );
            }
        }
        // Appending examples remains useful even when the active set is full.
        // Prefer the author's choice when they explicitly prune stale examples.
        let mut excess = cases.len().saturating_sub(ACTIVE_CASES);
        cases.retain(|case| {
            if excess > 0 && self.cases.contains(case) {
                excess -= 1;
                false
            } else {
                true
            }
        });
        let candidate = Self {
            files,
            cases,
            reason,
            evidence: Value::Null,
        };
        if !candidate.valid() {
            return Err("Use unique, short single-line examples and a concise explanation.".into());
        }
        Ok(candidate)
    }
    fn needs_adapter(&self) -> bool {
        !self.uses_runtime()
            && !self.files.contains_key("runtime.rs")
            && self.files.len() < 64
            && self.files.values().map(String::len).sum::<usize>() + ADAPTER.len() <= 128 * 1024
    }
    fn same_sources(&self, files: &Fields) -> bool {
        self.files == *files
            || (self.needs_adapter()
                && files.get("runtime.rs").is_some_and(|s| s == ADAPTER)
                && files.len() == self.files.len() + 1
                && self.files.iter().all(|(k, v)| files.get(k) == Some(v)))
    }
    fn write(&self, path: &Path) -> Result<()> {
        let parent = path.parent().ok_or(STORAGE)?;
        let dir = tempfile::tempdir_in(parent)?;
        for (name, text) in &self.files {
            fs::write(dir.path().join(name), text)?
        }
        if self.files.is_empty() {
            fs::write(dir.path().join("main.rs"), include_str!("builtin.rs"))?;
        }
        // Old suggestion-only revisions do not have a frame adapter. Offer
        // it when there is room, without overwriting any user module.
        if self.needs_adapter() {
            fs::write(dir.path().join("runtime.rs"), ADAPTER)?;
        }
        fs::write(
            dir.path().join("cases.json"),
            serde_json::to_vec_pretty(&self.cases).map_err(|_| STORAGE)?,
        )?;
        fs::write(dir.path().join("README.md"), include_str!("README.md"))?;
        if path.try_exists()? {
            let old = tempfile::tempdir_in(parent)?;
            fs::rename(path, old.path().join("old"))?;
            if let Err(error) = fs::rename(dir.path(), path) {
                fs::rename(old.path().join("old"), path)?;
                return Err(error.into());
            }
        } else {
            fs::rename(dir.path(), path)?;
        }
        Ok(())
    }
}
fn validate(text: &str) -> Result<()> {
    let data: Method = serde_json::from_str(text).map_err(|_| INVALID)?;
    ensure(text.len() <= 384 * 1024 && data.valid())
}

use crate::Profile;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    History,
    Test,
    Evolve { message: String },
    Restore { revision: String },
}

pub(super) struct Checkout {
    history: History,
    revision: String,
    method: Method,
}
impl Checkout {
    pub fn open(profile: &Profile) -> Result<Self> {
        let history = History::open(profile)?;
        let revision = history.current()?;
        let method = history.get(&revision)?;
        Ok(Self {
            history,
            revision,
            method,
        })
    }
    pub fn prepare(
        &self,
        ws: &Workspace,
        goal: &str,
        feed: &super::feed::Feed<'_>,
    ) -> Result<Runtime> {
        self.method.write(&ws.harness)?;
        Ok(Runtime::start(self, goal, feed))
    }
    fn commit(&mut self, method: Method, reason: &str) -> Result<Value> {
        let revision = self.history.save(&self.revision, &method, reason)?;
        self.revision = revision;
        self.method = method;
        Ok(
            json!({"activated":true,"revision":self.revision,"evidence":self.method.evidence,"effective":"next request"}),
        )
    }
    fn restore(&mut self, revision: &str) -> Result<Value> {
        let chosen = self.history.get(revision)?;
        self.commit(chosen, &format!("Restore {revision}"))
    }
    fn evaluate(&mut self, path: &Path, message: Option<String>) -> Result<Value> {
        let explanation = message.as_deref().unwrap_or("Trial");
        ensure(
            !explanation.trim().is_empty()
                && explanation.len() <= 512
                && !explanation.chars().any(char::is_control),
        )?;
        let mut candidate = match self.method.candidate(path, explanation.into()) {
            Ok(m) => m,
            Err(error) => return Ok(json!({"error":error,"activated":false})),
        };
        match trial::evaluate(&self.method, &mut candidate) {
            Err(error) => Ok(json!({"error":error,"activated":false})),
            Ok(report) if message.is_none() || report["eligible"] != true => {
                Ok(json!({"activated":false,"evidence":report}))
            }
            Ok(report) => {
                candidate.evidence = report;
                self.commit(candidate, explanation)
            }
        }
    }
    pub fn apply(&mut self, ws: &Workspace, action: Action) -> Result<Value> {
        let result = match action {
            Action::History => self.history.list()?,
            Action::Test => self.evaluate(&ws.harness, None)?,
            Action::Restore { revision } => self.restore(&revision)?,
            Action::Evolve { message } => self.evaluate(&ws.harness, Some(message))?,
        };
        if result["activated"] == true {
            self.method.write(&ws.harness)?;
        }
        Ok(result)
    }
}

pub fn history(profile: &Profile) -> Result<Value> {
    History::open(profile)?.list()
}
pub fn restore(profile: &Profile, revision: &str) -> Result<Value> {
    Checkout::open(profile)?.restore(revision)
}
pub fn evaluate(profile: &Profile, dir: &Path, reason: Option<String>) -> Result<Value> {
    ensure(dir.symlink_metadata()?.is_dir())?;
    Checkout::open(profile)?.evaluate(dir, reason)
}
pub fn export(profile: &Profile, dir: &Path) -> Result<Value> {
    let current = Checkout::open(profile)?;
    std::fs::create_dir(dir)?;
    let path = dir.canonicalize()?;
    current.method.write(&path)?;
    Ok(json!({"revision":current.revision,"directory":path}))
}
