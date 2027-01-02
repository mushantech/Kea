use super::*;
use crate::{
    agent::{context::Context, task::Completion},
    config::{Config, Credential, Provider},
    error::CANCELED,
};
use std::fs;

fn answered(p: &Profile, request: &str, answer: &str, revise: Option<Revision>) -> Result<String> {
    let mut chat = Session::open(p, "chat", None)?;
    let id = storage::new_id()?;
    let feed = Feed::new();
    chat.start(
        &id,
        request,
        "fixture",
        &feed,
        revise.as_ref(),
        &Default::default(),
    )?;
    let context = Context::new(json!({}), chat.prior(), request);
    chat.finish(
        &Ok(Completion {
            answer: answer.into(),
            memory: context.finish(answer),
            event: json!({"kind":"completed"}),
        }),
        &feed,
    )?;
    Ok(id)
}

#[test]
fn revisions_use_the_selected_parent_even_after_a_prior_replacement() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Profile::at(&tmp.path().join("state"))?;
    let a = answered(&p, "repeat", "same", None)?;
    let b = answered(&p, "repeat", "same", None)?;
    let c = answered(&p, "future", "is not earlier", None)?;
    assert_eq!(working_context(&p, "chat")?["sources"], json!([a, b, c]));
    let first = Revision {
        at: b.clone(),
        head: c.clone(),
    };
    let d = answered(&p, "new", "path", Some(first.clone()))?;
    assert_eq!(answered(&p, "stale", "fail", Some(first)), Err(STALE));
    let e = answered(
        &p,
        "again",
        "next",
        Some(Revision {
            at: d.clone(),
            head: d.clone(),
        }),
    )?;
    let p = Profile::at(p.path())?;
    assert_eq!(working_context(&p, "chat")?["sources"], json!([a, e]));
    assert_eq!(history(&p, "chat")?["path"], json!([a, e]));
    assert_eq!(history(&p, "chat")?["history"].as_array().unwrap().len(), 5);
    assert_eq!(conversation(&p, "chat")?["history"][1]["request"], "again");
    for (point, expected) in [
        (&b, json!([a, b])),
        (&c, json!([a, b, c])),
        (&d, json!([a, d])),
        (&e, json!([a, e])),
    ] {
        assert_eq!(checkpoint(&p, "chat", point)?["sources"], expected);
        let branch = library::fork(&p, &storage::new_id()?, "chat", point)?;
        assert_eq!(working_context(&p, &branch.id)?["sources"], expected);
        assert_ne!(
            history(&p, &branch.id)?["workspace"],
            history(&p, "chat")?["workspace"]
        );
    }
    Ok(())
}

#[test]
fn failed_or_interrupted_edit_does_not_replace_last_good_context() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Profile::at(&tmp.path().join("state"))?;
    let a = answered(&p, "original", "answer", None)?;
    let b = answered(&p, "later", "reply", None)?;
    let mut head = b.clone();
    for stop in [true, false] {
        let id = storage::new_id()?;
        let mut s = Session::open(&p, "chat", None)?;
        let feed = Feed::new();
        s.start(
            &id,
            "edited",
            "model",
            &feed,
            Some(&Revision {
                at: a.clone(),
                head,
            }),
            &Default::default(),
        )?;
        assert!(s.prior().is_empty());
        assert_eq!(
            library::fork(&p, &storage::new_id()?, "chat", &id).err(),
            Some(BUSY)
        );
        if stop {
            s.finish(&Err(CANCELED), &feed)?;
        }
        drop(s);
        let new = conversation(&p, "chat")?;
        assert_eq!(new["history"][0]["id"], a);
        assert_eq!(new["history"][1]["id"], b);
        assert_eq!(working_context(&p, "chat")?["sources"], json!([a, b]));
        head = id;
    }
    let c = answered(&p, "retry", "done", Some(Revision { at: b, head }))?;
    assert_eq!(working_context(&p, "chat")?["sources"], json!([a, c]));
    Ok(())
}

#[test]
fn legacy_prefix_never_resurrects_pruned_or_future_messages() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Profile::at(&tmp.path().join("state"))?;
    let dir = p.session("chat")?;
    let work = storage::private_dir(&dir.join("work"))?;
    let raw = json!({"project":work,
        "entries":[
            {"request":"removed","answer":"red","status":"answered"},
            {"request":"retained","answer":"green","status":"answered"},
            {"request":"future","answer":"blue","status":"answered"}
        ],
        "memory":[{"kind":"exchange","request":"retained","answer":"green"},
            {"kind":"note","text":"note from the future"},
            {"kind":"exchange","request":"future","answer":"blue"}]
    })
    .to_string();
    storage::save(&dir.join("state.json"), raw.as_bytes())?;
    let data = history(&p, "chat")?;
    let id = data["history"][1]["id"].as_str().unwrap();
    let child = library::fork(&p, &storage::new_id()?, "chat", id)?;
    assert!(child.fork.unwrap().partial_context);
    let next = working_context(&p, &child.id)?;
    assert_eq!(next["sources"], json!([id]));
    assert!(!next.to_string().contains("future"));
    assert!(!next.to_string().contains("removed"));
    assert_eq!(fs::read_to_string(dir.join("state.json"))?, raw);
    let last = data["history"][2]["id"].as_str().unwrap();
    answered(&p, "upgrade", "yes", None)?;
    assert_eq!(
        checkpoint(&p, "chat", last)?["items"][1]["text"],
        "note from the future"
    );
    assert_eq!(history(&p, "chat")?["history"][1]["id"], id);
    Ok(())
}

#[test]
fn context_selection_is_versioned_private_and_survives_more_messages() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = Profile::at(&temp.path().join("profile"))?;
    Config::new(
        Provider::Chat,
        "http://127.0.0.1:1".into(),
        "fixture".into(),
        None,
        Credential::Local,
    )?
    .save(&profile)?;
    let id = answered(&profile, "private", "one", None)?;
    let next = answered(&profile, "other", "two", None)?;
    let before = working_context(&profile, "chat")?;
    let build = |op: &str, items: Value| {
        serde_json::from_value::<ContextChange>(
            json!({"version":before["version"],"operation":op,"items":items}),
        )
        .unwrap()
    };
    let op = storage::new_id()?;
    let change = || build(&op, json!([{"index":1},{"text":"short note"}]));
    let s = Session::open(&profile, "chat", None)?;
    assert_eq!(set_context(&profile, "chat", change()), Err(BUSY));
    drop(s);
    assert!(
        set_context(
            &profile,
            "chat",
            build(&op, json!([{"source":id},{"index":0}]))
        )
        .is_err()
    );
    let receipt = set_context(&profile, "chat", change())?;
    assert_eq!(set_context(&profile, "chat", change())?, receipt);
    assert_eq!(
        set_context(&profile, "chat", build(&op, json!([]))),
        Err(INVALID)
    );
    assert_eq!(
        set_context(&profile, "chat", build(&storage::new_id()?, json!([]))),
        Err(STALE)
    );
    let after = answered(&profile, "post", "three", None)?;
    assert_eq!(
        working_context(&profile, "chat")?["sources"],
        json!([next, null, after])
    );
    let prior = checkpoint(&profile, "chat", &next)?;
    assert_eq!(prior["sources"], json!([next, null]));
    let branch = library::fork(&profile, &storage::new_id()?, "chat", &next)?;
    assert_eq!(
        working_context(&profile, &branch.id)?["items"],
        prior["items"]
    );
    let raw = history(&profile, "chat")?;
    assert_eq!(raw["history"][0]["request"], "private");
    assert_eq!(raw["history"][1]["contextChanges"][0], receipt);
    assert!(!raw.to_string().contains("fingerprint"));
    Ok(())
}
