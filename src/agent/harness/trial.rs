//! A method can be replaced directly or by a successor it generates. Both
//! recursive and frozen arms see only training misses. The host scores stdout.
use super::{
    Case, Fields, Method,
    runner::{Program, Trial},
};
use serde_json::{Value, json};

#[derive(PartialEq, Eq)]
struct Score(Vec<bool>);
impl Score {
    fn count(&self) -> usize {
        self.0.iter().filter(|v| **v).count()
    }
    fn preserves(&self, other: &Self) -> bool {
        self.0.iter().zip(&other.0).all(|(new, old)| *new || !*old)
    }
    fn beats(&self, other: &Self) -> bool {
        self.count() > other.count() && self.preserves(other)
    }
    fn misses(&self, cases: &[&Case]) -> String {
        cases
            .iter()
            .zip(&self.0)
            .filter(|(_, ok)| !**ok)
            .map(|(c, _)| format!("{}\t{}\n", c.feedback_input(), c.expected))
            .collect()
    }
}

fn score(program: Option<&Program>, tests: &[&Case]) -> Trial<Score> {
    score_as(None, program, tests)
}

// Match the live dispatch for both sides of a migration. Legacy advice
// programs never decide on frames. Runtime-only programs never emit advice.
fn score_as(method: Option<&Method>, program: Option<&Program>, tests: &[&Case]) -> Trial<Score> {
    let mut results = Vec::new();
    for c in tests {
        let active = method.is_none_or(|m| {
            if c.state.is_some() {
                m.uses_runtime()
            } else {
                m.uses_advice()
            }
        });
        let output = c.evaluate(program.filter(|_| active))?;
        results.push(output == c.expected);
    }
    Ok(Score(results))
}
#[derive(PartialEq, Eq)]
struct Arm {
    source: Fields,
    train: Score,
    test: Score,
    first: (Fields, Score),
    used_successor: bool,
}
fn arm(seed: &Fields, train: &[&Case], test: &[&Case], recursive: bool) -> Trial<Arm> {
    let mut source = seed.clone();
    let mut program = Program::build(&source, false)?;
    let mut current = score(Some(&program), train)?;
    let mut first = (Fields::new(), Score(Vec::new()));
    let mut used_successor = false;
    for generation in 0..2 {
        let optimizer = Program::build(&source, true)?;
        let mut proposal = optimizer.propose(&source, &current.misses(train))?;
        let successor = proposal
            .get("improve.rs")
            .ok_or("Keep a standalone improve.rs in each generation.")?
            .clone();
        let next = Program::build(&proposal, false)?;
        let result = score(Some(&next), train)?;
        if generation == 0 {
            first = (proposal.clone(), Score(result.0.clone()));
        }
        // Only install a successor when the next iteration will run it.
        // A final self-edit has never earned an activation.
        let retained = if recursive && generation == 0 {
            successor
        } else {
            source["improve.rs"].clone()
        };
        if result.beats(&current) {
            if generation > 0 && source["improve.rs"] != seed["improve.rs"] {
                used_successor = true
            }
            current = result;
            program = next;
            proposal.remove("improve.rs");
            source = proposal;
        }
        source.insert("improve.rs".into(), retained);
    }
    Ok(Arm {
        source,
        train: current,
        test: score(Some(&program), test)?,
        first,
        used_successor,
    })
}

pub(super) fn evaluate(old: &Method, candidate: &mut Method) -> Trial<Value> {
    let (test, train): (Vec<_>, Vec<_>) = candidate.cases.iter().partition(|c| c.holdout);
    if train.is_empty() || test.is_empty() {
        return Err("Include training and separate holdout examples in cases.json.".into());
    }
    if old.uses_runtime() && !candidate.uses_runtime() {
        return Err(
            "Keep runtime cases in both groups, or restore initial to disable the policy.".into(),
        );
    }
    let retired: Vec<_> = old
        .cases
        .iter()
        .filter(|c| !candidate.cases.contains(c))
        .collect();
    let baseline = old.program()?;
    let before = score_as(Some(old), baseline.as_ref(), &train)?;
    let unseen = score_as(Some(old), baseline.as_ref(), &test)?;
    let mut report =
        json!({"train":train.len(),"holdout":test.len(),"before":[before.count(),unseen.count()]});
    // A previously accepted optimizer can keep teaching without having to
    // outperform a frozen copy of itself on each new set of examples.
    let optimizer = candidate.files.get("improve.rs");
    let recursive = optimizer.is_some() && optimizer != old.files.get("improve.rs");
    let reuse = optimizer.is_some() && old.same_sources(&candidate.files);
    report["kind"] = json!(if recursive {
        "recursive"
    } else if reuse {
        "reuse"
    } else {
        "direct"
    });
    report["replayed"] = json!(false);
    report["retired"] = json!(retired.len());
    let (learned, transfer, qualified) = if recursive {
        let fixed = arm(&candidate.files, &train, &test, false)?;
        let evolving = arm(&candidate.files, &train, &test, true)?;
        let qualified = evolving.first == fixed.first
            && evolving.used_successor
            && evolving.train.beats(&fixed.train)
            && evolving.test.beats(&fixed.test);
        report["frozen"] = json!([fixed.train.count(), fixed.test.count()]);
        report["changedOptimizerUsed"] = json!(evolving.used_successor);
        report["sameFirstStep"] = json!(evolving.first == fixed.first);
        report["firstTrainingMatches"] = json!(evolving.first.1.count());
        if qualified
            && evolving.train.beats(&before)
            && evolving.test.beats(&unseen)
            && (arm(&candidate.files, &train, &test, false)? != fixed
                || arm(&candidate.files, &train, &test, true)? != evolving)
        {
            return Err(
                "The optimizer experiment did not replay. The active revision is unchanged.".into(),
            );
        }
        candidate.files = evolving.source;
        (evolving.train, evolving.test, qualified)
    } else if reuse {
        // Only the active optimizer is executed. Discard all self-edits in
        // this path, including a last-generation successor we never ran.
        let result = arm(&candidate.files, &train, &test, false)?;
        if result.train.beats(&before)
            && result.test.beats(&unseen)
            && arm(&candidate.files, &train, &test, false)? != result
        {
            return Err(
                "The active optimizer did not replay. The active revision is unchanged.".into(),
            );
        }
        candidate.files = result.source;
        report["changedOptimizerUsed"] = json!(false);
        (result.train, result.test, true)
    } else {
        let program = Program::build(&candidate.files, false)?;
        (
            score(Some(&program), &train)?,
            score(Some(&program), &test)?,
            true,
        )
    };
    let gained = learned.beats(&before) && transfer.beats(&unseen);
    report["after"] = json!([learned.count(), transfer.count()]);
    // Advice examples cannot promote a new execution policy by themselves.
    // Both splits must show a new correct runtime decision when behavior changes.
    let improved_policy = |group: &[&Case], old: &Score, new: &Score| {
        group
            .iter()
            .enumerate()
            .any(|(i, c)| c.state.is_some() && !old.0[i] && new.0[i])
    };
    let runtime = candidate.uses_runtime();
    let policy_gain =
        improved_policy(&train, &before, &learned) && improved_policy(&test, &unseen, &transfer);
    report["runtime"] = json!(runtime);
    report["policyGain"] = json!(policy_gain);
    report["eligible"] = json!(qualified && gained && (!runtime || policy_gain));
    report["unresolvedTraining"] = json!(learned.misses(&train));
    if report["eligible"] == true {
        // Recompile and replay the selected version, including previously
        // retained examples. A flaky success does not change the active head.
        let replay = Program::build(&candidate.files, false)?;
        if learned != score(Some(&replay), &train)? || transfer != score(Some(&replay), &test)? {
            return Err(
                "The selected method was not reproducible. The active revision is unchanged."
                    .into(),
            );
        }
        if !retired.is_empty() {
            let previous = score_as(Some(old), baseline.as_ref(), &retired)?;
            let next = score_as(Some(candidate), Some(&replay), &retired)?;
            report["retiredMatches"] = json!([previous.count(), next.count()]);
            if !next.preserves(&previous) {
                report["eligible"] = json!(false);
                report["regressionOnRetired"] = json!(true);
            }
        }
        report["replayed"] = json!(true);
    }
    Ok(report)
}
