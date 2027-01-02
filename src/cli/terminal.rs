//! Terminal presentation and public event streaming.
use kea::{
    agent::Agent,
    error::{CONFIG, INVALID, Problem, Result},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    io::{self, IsTerminal, Read, Write},
};

pub(super) fn line(label: &str) -> Result<Option<String>> {
    if !io::stdin().is_terminal() {
        return Err(CONFIG);
    }
    eprint!("{label}  ");
    io::stderr().flush()?;
    let mut value = String::new();
    if io::stdin().read_line(&mut value)? == 0 {
        return Ok(None);
    }
    Ok(Some(value.trim().into()))
}
pub(super) fn printable(s: &str) -> String {
    s.chars()
        .filter(|c| {
            matches!(c, '\n' | '\t')
                || (!c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        })
        .collect()
}
pub(super) fn display(data: &Value, compact: bool) {
    if compact {
        println!("{data}")
    } else if let Ok(text) = serde_json::to_string_pretty(data) {
        println!("{}", printable(&text))
    }
}
pub(super) fn stdin_prompt() -> Result<String> {
    let mut text = String::new();
    io::stdin()
        .take(32 * 1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    if text.trim().is_empty() {
        return Err(INVALID);
    }
    Ok(text)
}

pub(super) fn cost_label(event: &Value) -> Option<String> {
    let cost = &event["cost"];
    let value = cost["usd"].as_f64()?;
    let amount = if value > 0.0 && value < 0.000001 {
        "<$0.000001".to_owned()
    } else {
        let text = format!("{value:.6}");
        let trim = text.trim_end_matches('0');
        let decimals = trim.split_once('.').map_or(0, |(_, s)| s.len()).max(2);
        format!("≈USD {value:.decimals$}")
    };
    let basis = if cost["equivalent"] == true {
        " API equivalent"
    } else {
        ""
    };
    let note = if cost["interrupted"].as_u64().unwrap_or(0) > 0 {
        " · interrupted calls excluded"
    } else {
        ""
    };
    Some(format!("{amount}{basis}{note}"))
}

pub(super) async fn request(agent: &Agent, goal: &str, as_json: bool) -> Result<()> {
    let newline = Cell::new(false);
    let sink = |event: &Value| {
        if as_json {
            println!("{event}");
            return;
        }
        let text = || printable(event["text"].as_str().unwrap_or_default());
        match event["kind"].as_str() {
            Some("text") => {
                let s = text();
                print!("{s}");
                let _ = io::stdout().flush();
                newline.set(!s.ends_with('\n'))
            }
            Some("summary") => {
                eprint!("{}", text());
                let _ = io::stderr().flush();
            }
            Some("tool") => {
                if newline.replace(false) {
                    println!()
                }
                if let Some(script) = event["script"].as_str() {
                    eprintln!("$ {}", printable(script))
                } else {
                    eprintln!("[{}]", event["name"].as_str().unwrap_or("tool"))
                }
            }
            Some("inference") => eprintln!("[kea-model]"),
            Some("retry") => eprintln!(
                "\n[{} · retry {}/{} in {}s]",
                event["reason"].as_str().unwrap_or("connection"),
                event["attempt"],
                event["limit"],
                event["seconds"]
            ),
            Some("approval") if event["source"] == "local" && event["allowed"] == true => (),
            Some("approval" | "checkpoint") => eprintln!(
                "[{}]",
                printable(event["reason"].as_str().unwrap_or_default())
            ),
            Some("completed") => {
                if let Some(cost) = cost_label(event) {
                    eprintln!("[{cost}]");
                }
            }
            Some("result") if event["ok"] == false => eprintln!("[tool failed]"),
            Some("truncated") => eprintln!("[continuing an interrupted reply]"),
            Some("compact") => eprintln!("[compacted working context]"),
            Some("context" | "method") => eprintln!(
                "[{} {}]",
                event["kind"].as_str().unwrap_or_default(),
                event["status"].as_str().unwrap_or_default()
            ),
            Some("interrupted") => {
                eprintln!("[previous request interrupted, see history before repeating work]")
            }
            _ => (),
        }
    };
    let result = agent
        .run_until(goal, &sink, async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
    if newline.get() {
        println!()
    }
    result.map(|_| ())
}
pub(super) fn report(error: Problem, json: bool) {
    if json {
        println!(
            "{}",
            json!({"kind":"error","message":error.1,"code":error.0.as_u16()})
        )
    } else {
        eprintln!("kea: {error}")
    }
}
