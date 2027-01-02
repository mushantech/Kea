//! Fast decisions for an intentionally small, literal subset of Bash.
//! Unrecognized syntax, arbitrary programs and external effects go to the
//! channel reviewer. An undecidable review never grants host access.
use super::{Action, Task, Workspace, control::Verdict, json};
use crate::agent::{harness, provider::Call, session::tool};
use std::path::{Component, Path};

const DESTRUCTIVE: &str = "This command can delete data, discard changes or alter system access. Use a non-destructive operation or ask the user to handle it.";
const SENSITIVE: &str =
    "This command targets private credentials. Use the configured connection instead.";
const DOWNLOAD: &str = "Do not pipe a download into a shell. Download, inspect and verify the source before installing.";

enum Decision {
    Allow,
    Deny(&'static str),
    Review,
}

fn classify(action: &Action, ws: &Workspace, session: &str) -> Decision {
    match action {
        Action::Bash {
            script,
            model,
            scope,
        } => {
            let decision = shell(script, ws);
            if matches!(decision, Decision::Allow) && (*model || scope.is_some()) {
                Decision::Review
            } else {
                decision
            }
        }
        Action::Computer(plan)
            if matches!(plan.action(), "status" | "wait")
                || (plan.window.is_some()
                    && matches!(plan.action(), "observe" | "scroll")
                    && plan.web()) =>
        {
            Decision::Allow
        }
        Action::Harness(harness::Action::History | harness::Action::Test) => Decision::Allow,
        Action::Sessions(
            tool::Action::History { session: name, .. } | tool::Action::Context { session: name },
        ) if name.as_deref().is_none_or(|s| s == session) => Decision::Allow,
        _ => Decision::Review,
    }
}

// Only a literal, unambiguous command is eligible for the fast path. Quote
// expansion, redirects, globs, substitutions and comments require review.
fn shell(script: &str, ws: &Workspace) -> Decision {
    let mut local = true;
    let mut quoted = None;
    let mut word = String::new();
    let mut words = Vec::new();
    let mut download_pipe = false;
    let mut started = false;
    let mut chars = script.chars().chain(['\n']).peekable();
    while let Some(c) = chars.next() {
        if Some(c) == quoted {
            quoted = None;
        } else if c == '\\' && quoted != Some('\'') {
            local = false;
            if let Some(next) = chars.next()
                && next != '\n'
            {
                word.push(next);
            }
        } else if quoted.is_none() && matches!(c, '\'' | '"') {
            quoted = Some(c);
            started = true;
        } else if quoted.is_none() && matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&') {
            if started || !word.is_empty() {
                words.push(std::mem::take(&mut word));
                started = false;
            }
            if matches!(c, ' ' | '\t') {
                continue;
            }
            let single_pipe = c == '|' && chars.peek() != Some(&'|');
            if c == '&' && chars.peek() != Some(&'&') {
                local = false;
            }
            if matches!(c, '&' | '|') && chars.peek() == Some(&c) {
                chars.next();
            }
            if words.is_empty() {
                continue;
            }
            let args = words.iter().map(String::as_str).collect::<Vec<_>>();
            let name = args[0].rsplit('/').next().unwrap_or_default();
            if download_pipe
                && matches!(name, "bash" | "sh" | "zsh" | "fish" | "powershell" | "pwsh")
            {
                return Decision::Deny(DOWNLOAD);
            }
            download_pipe = single_pipe && matches!(name, "curl" | "wget");
            if let Some(reason) = danger(name, &args[1..]) {
                return Decision::Deny(reason);
            }
            local &= simple(&args, ws);
            words.clear();
        } else {
            if quoted != Some('\'') && (c == '$' || c == '\u{60}')
                || (quoted.is_none()
                    && matches!(
                        c,
                        '<' | '>'
                            | '*'
                            | '?'
                            | '['
                            | ']'
                            | '{'
                            | '}'
                            | '('
                            | ')'
                            | '~'
                            | '!'
                            | '#'
                            | '\r'
                    ))
            {
                local = false;
            }
            word.push(c);
            // Never allocate a token list proportional to a huge generated script.
            if words.len() > 256 || word.len() > 8192 {
                return Decision::Review;
            }
        }
    }
    if local && quoted.is_none() && words.is_empty() && word.is_empty() {
        Decision::Allow
    } else {
        Decision::Review
    }
}

fn danger(name: &str, args: &[&str]) -> Option<&'static str> {
    let executable = name.trim_end_matches(".exe").to_ascii_lowercase();
    match executable.as_str() {
        "rm" | "rmdir" | "unlink" | "shred" | "sudo" | "doas" | "mkfs" | "diskpart"
        | "shutdown" | "reboot" | "poweroff" | "wipefs" | "del" | "erase" | "remove-item"
        | "format" => return Some(DESTRUCTIVE),
        "find" if args.contains(&"-delete") => return Some(DESTRUCTIVE),
        "git" => {
            let mut words = args;
            while let ["-C" | "-c" | "--git-dir" | "--work-tree", _, rest @ ..] = words {
                words = rest;
            }
            let destructive = match words {
                ["clean" | "rm", ..] => true,
                ["reset", rest @ ..] => rest.contains(&"--hard"),
                ["push", rest @ ..] => rest
                    .iter()
                    .any(|a| a.starts_with("--force") || *a == "-f" || a.starts_with('+')),
                _ => false,
            };
            if destructive {
                return Some(DESTRUCTIVE);
            }
        }
        "dd" if args.iter().any(|a| a.starts_with("of=/dev/")) => return Some(DESTRUCTIVE),
        "command" | "exec" | "env" => {
            if let Some(i) = args
                .iter()
                .position(|w| !w.starts_with('-') && !w.contains('='))
            {
                return danger(
                    args[i].rsplit('/').next().unwrap_or_default(),
                    &args[i + 1..],
                );
            }
        }
        _ => {}
    }
    if !matches!(name, "echo" | "printf")
        && args.iter().any(|arg| {
            arg.split(['/', '\\']).any(|part| {
                matches!(
                    part.to_ascii_lowercase().as_str(),
                    ".ssh"
                        | ".gnupg"
                        | ".aws"
                        | ".netrc"
                        | ".npmrc"
                        | "id_rsa"
                        | "id_ed25519"
                        | ".env"
                        | ".git-credentials"
                )
            })
        })
    {
        return Some(SENSITIVE);
    }
    None
}

fn inside(root: &Path, path: &str) -> bool {
    let mut current = root.to_path_buf();
    if path.is_empty() || path.contains(['\\', ':']) {
        return false;
    }
    for part in Path::new(path).components() {
        match part {
            Component::CurDir => continue,
            Component::Normal(s) if !s.as_encoded_bytes().starts_with(b".") => current.push(s),
            _ => return false,
        }
        let Ok(info) = current.symlink_metadata() else {
            return false;
        };
        if !info.is_dir() && !info.is_file() {
            return false;
        }
        #[cfg(unix)]
        if info.is_file() && std::os::unix::fs::MetadataExt::nlink(&info) != 1 {
            return false;
        }
        #[cfg(windows)]
        if std::os::windows::fs::MetadataExt::file_attributes(&info) & 0x400 != 0 {
            return false;
        }
    }
    true
}
fn simple(words: &[&str], ws: &Workspace) -> bool {
    let args = &words[1..];
    // A filename starting with '-' must be written as './-name'. Otherwise
    // a file matching a utility option could change the meaning of a command.
    let path = |s: &str| !s.starts_with('-') && inside(&ws.work, s);
    let flags = |s: &str, allowed: &str| {
        s.starts_with('-') && !s.starts_with("--") && s[1..].chars().all(|c| allowed.contains(c))
    };
    match words[0] {
        "true" | "false" | "pwd" | "echo" => true,
        "date" | "whoami" | "id" | "arch" => args.is_empty(),
        "test" => matches!(args, ["-e" | "-f" | "-s" | "-d" | "-r" | "-x", file] if path(file)),
        "basename" | "dirname" => matches!(args, [file] if !file.starts_with('-')),
        "sort" => args.iter().all(|s| flags(s, "bnruf") || path(s)),
        "uniq" => args.iter().all(|s| flags(s, "cdu")),
        "diff" => matches!(args, [a,b] | ["-u" | "-q", a,b] if path(a) && path(b)),
        "find" => {
            // One validated root, no actions or link following.
            let Some((root, options)) = args.split_first() else {
                return false;
            };
            if matches!(*root, "!" | "(" | ")") || !path(root) {
                return false;
            }
            let mut rest = options;
            while !rest.is_empty() {
                rest = match rest {
                    ["-type", "f" | "d", more @ ..]
                    | ["-name" | "-iname", _, more @ ..]
                    | ["-print", more @ ..] => more,
                    ["-maxdepth" | "-mindepth", n, more @ ..] if n.parse::<u32>().is_ok() => more,
                    _ => return false,
                }
            }
            true
        }
        "printf" => !args.iter().any(|s| s.starts_with("-v") || s.contains("%n")),
        "set" => matches!(args, ["-e" | "-eu" | "-u" | "-ue"] | ["-euo", "pipefail"]),
        "git" => args == ["--version"],
        "uname" => args.iter().all(|s| flags(s, "asnrvmpio")),
        "ls" => args
            .iter()
            .all(|s| flags(s, "laAthSr1Fd") || *s == "--" || path(s)),
        "cat" => args
            .iter()
            .all(|s| flags(s, "bensuvET") || *s == "--" || path(s)),
        "wc" => args
            .iter()
            .all(|s| flags(s, "lcmwL") || *s == "--" || path(s)),
        "head" | "tail" => {
            let files = match args {
                ["-n", n, rest @ ..] if n.parse::<u32>().is_ok() => rest,
                [n, rest @ ..]
                    if n.strip_prefix('-')
                        .is_some_and(|n| n.parse::<u32>().is_ok()) =>
                {
                    rest
                }
                _ => args,
            };
            files.iter().copied().all(path)
        }
        "grep" => {
            let mut iter = args.iter().skip_while(|s| flags(s, "invEFlwcxoHh"));
            iter.next().is_some_and(|pattern| !pattern.starts_with('-')) && iter.all(|s| path(s))
        }
        "sed" => {
            matches!(args, ["-n", range, files @ ..] if range.strip_suffix('p').is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c==',')) && files.iter().copied().all(path))
        }
        _ => false,
    }
}

impl Task<'_> {
    pub(super) async fn approval(
        &self,
        goal: &str,
        (step, index): (u32, usize),
        call: &Call,
        action: &mut Action,
        context: &super::Context,
        window: &mut crate::config::desktop::surface::Window,
    ) -> (Option<String>, bool) {
        let name = call.name();
        let mut model = None;
        let mut decision = classify(action, &self.ws, self.session);
        let mut targets = None;
        if matches!(decision, Decision::Review)
            && let Action::Computer(plan) = action
        {
            match super::computer::review_targets(plan, window).await {
                Ok(summary) => targets = summary,
                Err(_) => {
                    decision = Decision::Deny(
                        "The background target is unavailable. Observe the page before trying again.",
                    )
                }
            }
        }
        let verdict = match decision {
            Decision::Allow => Verdict::new("approve", "Local safety check passed."),
            Decision::Deny(reason) => Verdict::new("deny", reason),
            Decision::Review => {
                let mut input = json!({"goal":goal,"project":self.ws.work,"proposal":call,"permissions":"local user, direct network"});
                if let Some(summary) = targets {
                    input["untrustedWebTargets"] = summary;
                }
                let requests = context
                    .recent_memory()
                    .filter_map(|item| match item {
                        super::Memory::Exchange {
                            request,
                            source: Some(_),
                            ..
                        } => Some(super::control::excerpt(request, 512)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                if !requests.is_empty() {
                    input["recentUserRequests"] = json!(requests);
                }
                let main = self.connection.main_config();
                let bytes =
                    input.to_string().len() + super::control::permission_prompt(&input).len();
                let mut current = main.approval_config(bytes).await;
                let mut fallback = false;
                loop {
                    let secondary = current.model != main.model;
                    self.feed.emit(json!({"kind":"review","turn":step,"purpose":"permission","index":index,"name":name,"model":current.model,"fallback":fallback}));
                    model = Some(current.model.clone());
                    let reviewer = self.connection.reviewer(&current);
                    // The optional reviewer must not consume the primary retry
                    // budget. A denial or malformed verdict is final.
                    let quick = super::Feed::observe(&|_| {});
                    match super::control::permission(
                        &reviewer,
                        input.clone(),
                        if secondary { &quick } else { self.feed },
                    )
                    .await
                    {
                        Ok(result) => break result,
                        Err(e) => {
                            if secondary && super::Connection::reviewer_unavailable(e) {
                                current.mark_unavailable();
                                if !fallback {
                                    fallback = true;
                                    current = main.approval_config(bytes).await;
                                    continue;
                                }
                            }
                            break Verdict::new(
                                "deny",
                                "The reviewer could not verify this action. Check the channel or clarify the request.",
                            );
                        }
                    }
                }
            }
        };
        let local = model.is_none();
        if local {
            self.connection.local_check();
        }
        let allowed = verdict.decision == "approve";
        self.feed.emit(json!({"kind":"approval","turn":step,"index":index,"name":name,"allowed":allowed,"reason":verdict.reason,"source":if local {"local"} else {"model"},"model":model}));
        ((!allowed).then_some(verdict.reason), local)
    }
}
