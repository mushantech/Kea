//! Profile-scoped operations for the model. Session IDs are resolved by the
//! host. No operation accepts a path, role, access mode or arbitrary journal.
use super::{conversation, history, library, working_context};
use crate::{
    Profile,
    error::{INVALID, Result},
    storage,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Action {
    List,
    History {
        session: Option<String>,
        original: Option<bool>,
        offset: Option<usize>,
        limit: Option<usize>,
    },
    Context {
        session: Option<String>,
    },
    Create {
        parent: Option<String>,
    },
    Fork {
        session: Option<String>,
        at: String,
    },
    Rename {
        session: Option<String>,
        title: String,
    },
    Archive {
        session: Option<String>,
    },
    Restore {
        session: String,
    },
}

pub(crate) fn definition() -> Value {
    json!({"type":"function","function":{
        "name":"sessions",
        "description":"Manage the owner's local conversations when requested. Omit session for this chat. List returns IDs. History returns messages and IDs, optionally original submission order. Context shows retained memory. Create a private chat or pass parent to reuse a project's folder. Fork through a saved message ID. Archive is reversible. No file copies or permission changes.",
        "parameters":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
            "action":{"type":"string","enum":["list","history","context","create","fork","rename","archive","restore"]},
            "session":{"type":"string"},"parent":{"type":"string"},"at":{"type":"string"},
            "title":{"type":"string"},"original":{"type":"boolean"},
            "offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1}
        }}
    }})
}

impl Action {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::List => "list",
            Self::History { .. } => "history",
            Self::Context { .. } => "context",
            Self::Create { .. } => "create",
            Self::Fork { .. } => "fork",
            Self::Rename { .. } => "rename",
            Self::Archive { .. } => "archive",
            Self::Restore { .. } => "restore",
        }
    }

    pub(crate) fn run(
        self,
        profile: &Profile,
        current: &str,
        working: impl FnOnce() -> Value,
    ) -> Result<Value> {
        let resolve = |name: Option<String>| {
            let id = name.unwrap_or_else(|| current.to_owned());
            library::require(profile, &id)
        };
        match self {
            Self::List => {
                let items=profile.sessions()?.into_iter().filter_map(|id|library::require(profile,&id).ok())
                    .map(|c|json!({"id":c.id,"title":c.title,"archived":c.archived,"updated":c.updated,"fork":c.fork}))
                    .collect::<Vec<_>>();
                Ok(json!({"current":current,"items":items}))
            }
            Self::Create { parent } => Ok(json!(library::create(
                profile,
                &storage::new_id()?,
                parent.as_deref()
            )?)),
            Self::Fork { session, at } => Ok(json!(library::fork(
                profile,
                &storage::new_id()?,
                &resolve(session)?.id,
                &at
            )?)),
            Self::History {
                session,
                original,
                offset,
                limit,
            } => {
                let id = resolve(session)?.id;
                let data = if original == Some(true) {
                    history(profile, &id)?
                } else {
                    conversation(profile, &id)?
                };
                let records = data["history"].as_array().ok_or(INVALID)?;
                let start = offset.unwrap_or(0);
                let n = limit.unwrap_or(20);
                storage::ensure(n > 0)?;
                // Do not recursively include prior tool results in each new call.
                let page = records
                    .iter()
                    .skip(start)
                    .take(n)
                    .map(|e| {
                        json!({
                            "id":e["id"],"status":e["status"],"request":e["request"],
                            "answer":e["answer"],"replaces":e["replaces"]
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({"session":id,"total":records.len(),"offset":start,"history":page}))
            }
            Self::Context { session } => {
                let id = resolve(session)?.id;
                if id == current {
                    return Ok(working());
                }
                let mut data = working_context(profile, &id)?;
                data.as_object_mut().ok_or(INVALID)?.remove("messages");
                Ok(data)
            }
            op => {
                let (id, title, archive) = match op {
                    Self::Rename { session, title } => (session, Some(title), None),
                    Self::Archive { session } => (session, None, Some(true)),
                    Self::Restore { session } => (Some(session), None, Some(false)),
                    _ => unreachable!(),
                };
                let mut chat = resolve(id)?;
                chat.edit(profile, title, archive)?;
                Ok(json!({"id":chat.id,"archived":chat.archived,"title":chat.title}))
            }
        }
    }
}
