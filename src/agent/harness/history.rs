//! The runtime owns this bare repository. No project settings, hooks or remotes
//! participate. Reverting always appends a commit and keeps the evidence.
use super::{Method, validate};
use crate::{
    Profile,
    error::{GIT, INVALID, Result},
    storage::{self, ensure},
};
use git2::{ErrorCode, Oid, Repository, Signature};
use serde_json::{Value, json};
use std::path::PathBuf;

const INITIAL: &str = "initial";
const FILE: &str = "method.json";
pub(super) struct History {
    dir: PathBuf,
    repo: Repository,
}
impl History {
    pub fn open(profile: &Profile) -> Result<Self> {
        let dir = storage::private_dir(&profile.root.join("harness"))?;
        let path = dir.join("history.git");
        if !path.try_exists()? {
            let _lock = storage::lock(&dir)?;
            if !path.try_exists()? {
                Repository::init_bare(&path)?;
            }
        }
        ensure(path.symlink_metadata()?.is_dir())?;
        let repo = Repository::open_bare(path)?;
        Ok(Self { dir, repo })
    }
    fn head(&self) -> Result<Option<Oid>> {
        match self.repo.head() {
            Ok(head) => head.target().map(Some).ok_or(GIT),
            Err(e) if e.code() == ErrorCode::UnbornBranch => Ok(None),
            _ => Err(GIT),
        }
    }
    pub fn current(&self) -> Result<String> {
        Ok(self
            .head()?
            .map_or_else(|| INITIAL.into(), |id| id.to_string()))
    }
    pub fn get(&self, revision: &str) -> Result<Method> {
        if revision == INITIAL {
            return Ok(Method::default());
        }
        let head = self.head()?.ok_or(GIT)?;
        let oid = Oid::from_str(revision).map_err(|_| INVALID)?;
        ensure(
            revision == oid.to_string()
                && (head == oid || self.repo.graph_descendant_of(head, oid)?),
        )?;
        let tree = self.repo.find_commit(oid)?.tree()?;
        let blob = self.repo.find_blob(tree.get_name(FILE).ok_or(GIT)?.id())?;
        let text = std::str::from_utf8(blob.content()).map_err(|_| GIT)?;
        validate(text)?;
        serde_json::from_str(text).map_err(|_| GIT)
    }
    pub fn list(&self) -> Result<Value> {
        let revision = self.current()?;
        let method = self.get(&revision)?;
        let mut items = Vec::new();
        if revision != INITIAL {
            let mut walk = self.repo.revwalk()?;
            walk.push(Oid::from_str(&revision)?)?;
            for id in walk {
                let c = self.repo.find_commit(id?)?;
                items.push(json!({"revision":c.id().to_string(),"message":c.summary().unwrap_or_default(),"timestamp":c.time().seconds()}));
            }
        }
        Ok(
            json!({"policy":if method.uses_runtime() {"custom"} else {"builtin"},"revision":revision,"history":items,"reason":method.reason,"evidence":method.evidence}),
        )
    }
    pub fn save(&self, base: &str, method: &Method, reason: &str) -> Result<String> {
        let raw = serde_json::to_string(method).map_err(|_| GIT)?;
        validate(&raw)?;
        let _guard = storage::lock(&self.dir)?;
        if base != self.current()? {
            return Err(GIT);
        }
        let parent = self
            .head()?
            .map(|oid| self.repo.find_commit(oid))
            .transpose()?;
        let parents: Vec<_> = parent.iter().collect();
        let mut builder = self.repo.treebuilder(None)?;
        builder.insert(FILE, self.repo.blob(raw.as_bytes())?, 0o100644)?;
        let tree = self.repo.find_tree(builder.write()?)?;
        let author = Signature::now("Local harness", "harness@localhost")?;
        let id = self
            .repo
            .commit(Some("HEAD"), &author, &author, reason, &tree, &parents)?;
        Ok(id.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_changes_conflict_and_restore_keeps_history() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let profile = Profile::at(&tmp.path().join("private"))?;
        let first = History::open(&profile)?;
        let stale = History::open(&profile)?;
        let method = Method {
            reason: "trial".into(),
            ..Method::default()
        };
        let rev = first.save(INITIAL, &method, "trial")?;
        assert_eq!(stale.save(INITIAL, &method, "lost"), Err(GIT));
        assert!(first.get(&rev[..6]).is_err());
        let restored = first.save(&rev, &first.get(INITIAL)?, "restore")?;
        assert_ne!(rev, restored);
        assert_eq!(first.get(&rev)?.reason, "trial");
        assert_eq!(first.list()?["history"].as_array().unwrap().len(), 2);
        Ok(())
    }
}
