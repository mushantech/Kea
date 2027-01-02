use super::*;
#[cfg(unix)]
pub(super) use crate::agent::workspace::rust_runtime;
#[cfg(windows)]
pub(super) fn rust_runtime() -> Option<()> {
    // These probes require the optional offline Linux toolchain, not rustc.exe.
    std::env::var_os("KEA_WSL_DISTRO")
        .filter(|v| !v.is_empty())
        .map(|_| ())
}

fn example(input: &str, expected: &str, holdout: bool) -> Case {
    Case {
        input: input.into(),
        state: None,
        expected: expected.into(),
        holdout,
    }
}
fn cases() -> Vec<Case> {
    let mut rows = Vec::new();
    for (prefix, answer) in [
        ("open", "read"),
        ("change", "edit"),
        ("review", "compare"),
        ("chat", ""),
    ] {
        for (suffix, held) in [("example one", false), ("unseen example", true)] {
            rows.push(example(&format!("{prefix} {suffix}"), answer, held));
        }
    }
    rows
}
const BASIC: &str = r#"
use std::io::Read;
fn main(){
    let mut text=String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let input=text.trim();
    // rules
}
"#;
// Synthetic evidence only. The initial optimizer accepts one new category.
// Its successor composes all remaining independent rules from current misses.
const SEED: &str = r###"
use std::fs::{read_to_string,write};
fn main(){
    let width=1;
    let mut code=read_to_string("main.rs").unwrap();
    let misses=read_to_string("feedback.tsv").unwrap();
    assert!(!misses.contains("unseen"));
    assert!(!std::path::Path::new("cases.json").exists());
    for line in misses.lines().take(width) {
        let (input,answer)=line.split_once('\t').unwrap();
        let prefix=input.split_once(' ').unwrap().0;
        let rule=format!("if input.starts_with({prefix:?}) {{println!({answer:?});return}}\n// rules");
        code=code.replace("// rules",&rule);
    }
    write("main.rs",code).unwrap();
    let optimizer=read_to_string("improve.rs").unwrap();
    if width == 1 {
        write("improve.rs",optimizer.replacen("let width=1;","let width=20;",1)).unwrap();
    } else {
        // An untested generation must never be published as the active optimizer.
        write("improve.rs","invalid untested successor").unwrap();
    }
}
"###;

#[test]
fn only_a_replayed_gain_can_win_against_the_frozen_optimizer() {
    if rust_runtime().is_none() {
        return;
    }
    let mut method = Method {
        cases: cases(),
        files: Fields::from([
            ("main.rs".into(), BASIC.into()),
            ("improve.rs".into(), SEED.into()),
        ]),
        ..Default::default()
    };
    let report = trial::evaluate(&Method::default(), &mut method).unwrap();
    assert_eq!(report["before"], json!([1, 1]));
    assert_eq!(report["frozen"], json!([3, 3]));
    assert_eq!(report["after"], json!([4, 4]));
    assert_eq!(report["eligible"], true);
    assert_eq!(report["changedOptimizerUsed"], true);
    assert_eq!(report["kind"], "recursive");
    assert_eq!(report["replayed"], true);
    assert_eq!(report["firstTrainingMatches"], 2);
    assert!(method.files["improve.rs"].contains("let width=20;"));
    let exe = method.program().unwrap().unwrap();
    assert_eq!(
        exe.invoke("review a separate user request").unwrap(),
        "compare"
    );
    assert_eq!(exe.invoke("unrelated task").unwrap(), "");
    method.files.remove("improve.rs");
    let before = method.clone();
    let flat = trial::evaluate(&before, &mut method).unwrap();
    assert_eq!(flat["eligible"], false);
    assert_eq!(flat["kind"], "direct");
    assert_eq!(flat["replayed"], false);
    method
        .files
        .insert("main.rs".into(), "fn main(){println!(\"read\")}".into());
    let regression = trial::evaluate(&before, &mut method).unwrap();
    assert_eq!(regression["eligible"], false);
    eprintln!("Paired synthetic trial {report}");
}

#[test]
fn a_learned_optimizer_can_teach_again_or_stay_dormant_during_direct_edits() {
    if rust_runtime().is_none() {
        return;
    }
    let saved = SEED.replacen("let width=1;", "let width=20;", 1);
    let active = Method {
        cases: vec![
            example("chat short", "", false),
            example("chat unseen", "", true),
        ],
        files: Fields::from([
            ("main.rs".into(), BASIC.into()),
            ("improve.rs".into(), saved.clone()),
        ]),
        ..Default::default()
    };
    // An older suggestion-only checkout also receives the unedited adapter.
    let mut next = active.clone();
    next.files.insert("runtime.rs".into(), ADAPTER.into());
    next.cases.extend([
        example("plan a", "design", false),
        example("plan unseen", "design", true),
    ]);
    let report = trial::evaluate(&active, &mut next).unwrap();
    assert_eq!(report["kind"], "reuse");
    assert_eq!(report["eligible"], true);
    assert_eq!(report["replayed"], true);
    assert_eq!(report["changedOptimizerUsed"], false);
    assert_eq!(next.files["improve.rs"], saved);
    assert!(next.files["main.rs"].contains("design"));
    let mut direct = next.clone();
    direct.cases.extend([
        example("verify a", "check", false),
        example("verify unseen", "check", true),
    ]);
    let source = &direct.files["main.rs"];
    let source = source.replace(
        "// rules",
        r#"if input.starts_with("verify") {println!("check");}"#,
    );
    direct.files.insert("main.rs".into(), source);
    let report = trial::evaluate(&next, &mut direct).unwrap();
    assert_eq!(report["kind"], "direct");
    assert_eq!(report["eligible"], true);
    assert_eq!(direct.files["improve.rs"], saved);
    let mut replacement = direct.clone();
    replacement
        .files
        .insert("improve.rs".into(), "fn main() {}".into());
    let report = trial::evaluate(&direct, &mut replacement).unwrap();
    assert_eq!(report["kind"], "recursive");
    assert_eq!(report["eligible"], false);
}

#[test]
fn invalid_sources_and_tampered_evidence_cannot_replace_a_method() {
    let active = Method {
        files: Fields::from([("main.rs".into(), BASIC.into())]),
        cases: cases(),
        ..Default::default()
    };
    let mut invalid = active.clone();
    invalid.files.insert("../bad.rs".into(), String::new());
    assert!(!invalid.valid());
    invalid = active.clone();
    invalid.cases.push(active.cases[0].clone());
    assert!(!invalid.valid());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("harness");
    active.write(&path).unwrap();
    fs::write(path.join("cases.json"), "[]").unwrap();
    assert!(active.candidate(&path, "change".into()).is_err());
    assert!(
        validate(r#"{"files":{},"cases":[],"reason":"","evidence":null,"owner":"different"}"#)
            .is_err()
    );
}

#[test]
fn runner_keeps_request_data_out_of_the_shell_and_has_no_web_or_account() {
    if rust_runtime().is_none() {
        return;
    }
    let code = r#"fn main(){
        assert!(std::env::var_os("KEA_UI").is_none());
        assert!(std::env::var_os("KEA_HARNESS").is_none());
        assert!(std::env::var_os("https_proxy").is_none());
        assert!(!std::path::Path::new("feedback.tsv").exists());
        assert!(!std::path::Path::new("cases.json").exists());
        assert!(!std::path::Path::new("seen").exists());
        std::fs::write("seen","1").unwrap();
        println!("{}",std::io::read_to_string(std::io::stdin()).unwrap());
    }"#;
    let mut files = Fields::from([("main.rs".into(), code.into())]);
    let program = Program::build(&files, false).unwrap();
    for input in ["$(printf changed)", "'\nplain text"] {
        assert_eq!(program.invoke(input).unwrap(), input)
    }
    files.insert(
        "main.rs".into(),
        "fn main(){unsafe {std::ptr::read_volatile(&1);}}".into(),
    );
    assert!(Program::build(&files, false).is_err());
}

#[test]
fn a_full_method_can_keep_learning_without_relabelling_prior_cases() {
    let active = Method {
        files: Fields::from([("main.rs".into(), BASIC.into())]),
        cases: (0..ACTIVE_CASES)
            .map(|i| example(&format!("old {i}"), "", i % 2 == 1))
            .collect(),
        ..Default::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("harness");
    active.write(&path).unwrap();
    let mut items = active.cases.clone();
    items.extend([
        example("fresh", "ok", false),
        example("fresh transfer", "ok", true),
    ]);
    let prepare = |items: &[Case]| {
        fs::write(path.join("cases.json"), serde_json::to_vec(items).unwrap()).unwrap();
        active.candidate(&path, "more evidence".into())
    };
    let next = prepare(&items).unwrap();
    assert_eq!(next.cases.len(), ACTIVE_CASES);
    assert!(next.cases == items[2..]);
    items[0].expected = "different".into();
    assert!(prepare(&items).is_err());
    items[0] = active.cases[0].clone();
    items[0].holdout = true;
    assert!(prepare(&items).is_err());
    items.push(active.cases[0].clone());
    assert!(prepare(&items).is_err());
}

#[test]
fn retiring_a_case_cannot_conceal_a_regression() {
    if rust_runtime().is_none() {
        return;
    }
    let old = Method {
        files: Fields::from([("main.rs".into(), r#"fn main(){println!("old")}"#.into())]),
        cases: vec![example("keep", "old", true)],
        ..Default::default()
    };
    let mut next = Method {
        files: Fields::from([("main.rs".into(), r#"fn main(){println!("new")}"#.into())]),
        cases: vec![
            example("added", "new", false),
            example("another", "new", true),
        ],
        ..Default::default()
    };
    let report = trial::evaluate(&old, &mut next).unwrap();
    assert_eq!(report["after"], json!([1, 1]));
    assert_eq!(report["retiredMatches"], json!([1, 0]));
    assert_eq!(report["regressionOnRetired"], true);
    assert_eq!(report["eligible"], false);
    next.files.insert(
        "main.rs".into(),
        r#"
        fn main(){
            let s = std::io::read_to_string(std::io::stdin()).unwrap();
            println!("{}", if s=="keep" { "old" } else { "new" });
        }
    "#
        .into(),
    );
    let report = trial::evaluate(&old, &mut next).unwrap();
    assert_eq!(report["retiredMatches"], json!([1, 1]));
    assert_eq!(report["eligible"], true);
}

#[test]
fn initial_source_is_the_running_policy_and_cannot_win_against_itself() {
    use builtin::runtime::Frame;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("active");
    Method::default().write(&path).unwrap();
    let frame = Frame {
        items: vec!["h0 first\nsecond".into(), "r0 $HOME".into()],
        tools: vec!["bash".into()],
        ..Default::default()
    };
    let mut before = example("One request", "", false);
    before.state = Some(frame.clone());
    let mut after = example("One request", "pause", true);
    after.state = Some(Frame {
        step: 3,
        persistent: true,
        review: true,
        idle: 2,
        ..Default::default()
    });
    fs::write(
        path.join("cases.json"),
        serde_json::to_vec(&[before, after]).unwrap(),
    )
    .unwrap();
    let mut candidate = Method::default().candidate(&path, "Trial".into()).unwrap();
    assert_eq!(candidate.files["main.rs"], include_str!("builtin.rs"));
    assert_eq!(
        candidate.files["runtime.rs"],
        include_str!("builtin/runtime.rs")
    );
    for invalid in [
        "pause",
        "hide=computer",
        "keep=r0,h0",
        "hide=bash,bash",
        "keep=h0,h0",
        "compact=101",
        "note=a\nb",
        "cue=a\nb",
        "cue= ",
        "keep=h9",
        "grant=full",
    ] {
        let mut case = example("trial", invalid, false);
        case.state = Some(frame.clone());
        assert!(!case.valid_plan(), "{invalid}");
    }
    if rust_runtime().is_none() {
        return;
    }
    let report = trial::evaluate(&Method::default(), &mut candidate).unwrap();
    assert_eq!(report["before"], json!([1, 1]));
    assert_eq!(report["after"], report["before"]);
    assert_eq!(report["eligible"], false);
}

#[test]
fn advice_migrates_without_becoming_a_runtime_or_disabling_one() {
    if rust_runtime().is_none() {
        return;
    }
    let old = Method {
        files: Fields::from([(
            "main.rs".into(),
            r#"fn main(){println!("legacy suggestion")}"#.into(),
        )]),
        cases: vec![example("normal", "legacy suggestion", false)],
        ..Default::default()
    };
    let mut mixed = old.clone();
    mixed.files.insert(
        "main.rs".into(),
        r#"fn main(){
        if std::path::Path::new("frame").exists() { println!("compact=60"); }
        else { println!("legacy suggestion"); }
    }"#
        .into(),
    );
    for (s, h) in [("training", false), ("transfer", true)] {
        let mut case = example(s, "compact=60", h);
        case.state = Some(Default::default());
        mixed.cases.push(case);
    }
    let gain = trial::evaluate(&old, &mut mixed).unwrap();
    assert_eq!(gain["before"], json!([1, 0]));
    assert_eq!(gain["eligible"], true);
    let mut next = mixed.clone();
    next.cases.retain(|c| c.state.is_none());
    next.cases
        .push(example("unseen", "legacy suggestion", true));
    assert!(trial::evaluate(&mixed, &mut next).is_err());
}
