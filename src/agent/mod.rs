//! Public entry points for the CLI and other local clients.
mod context;
mod feed;
pub mod harness;
mod model_pipe;
mod provider;
mod sandbox;
mod session;
mod task;
pub mod ui;
use crate::{
    Profile,
    config::Config,
    error::{CANCELED, Result, STORAGE, UNCONFIGURED},
    runtime, storage,
};
use feed::Feed;
pub use feed::append_event;
pub use provider::Effort;
use sandbox::{Workspace, browser, workspace};
use serde_json::{Value, json};
pub use session::{
    ContextChange, Revision, STALE, checkpoint, conversation, history, library, session_name,
    set_context, working_context,
};
use std::{future::Future, path::PathBuf, time::Duration};

#[derive(Default, Clone)]
pub struct Options {
    pub session: Option<String>,
    pub workspace: Option<PathBuf>,
    pub offline: bool,
    /// Opt in for this invocation only. Never derived from a project or a prompt.
    pub full_access: bool,
    pub effort: Effort,
}

pub fn request_id() -> Result<String> {
    storage::new_id()
}

/// Live UI observations are ephemeral. No working payload enters the event journal.
pub struct Interaction<'a> {
    pub event: &'a dyn Fn(&Value),
    pub working: Option<&'a dyn Fn(Value)>,
    pub revision: Option<&'a Revision>,
}

pub struct Agent {
    profile: Profile,
    options: Options,
}

impl Agent {
    pub fn new(profile: Profile, options: Options) -> Self {
        Self { profile, options }
    }
    pub async fn run(&self, goal: &str, sink: &dyn Fn(&Value)) -> Result<String> {
        self.run_until(goal, sink, std::future::pending()).await
    }
    pub async fn run_until(
        &self,
        goal: &str,
        sink: &dyn Fn(&Value),
        stop: impl Future<Output = ()>,
    ) -> Result<String> {
        let config = Config::load(&self.profile)?;
        self.run_request(&request_id()?, &config, goal, sink, stop)
            .await
    }

    /// Keep the accepted ID and model stable across UI refreshes and
    /// concurrent model changes in other conversations.
    pub async fn run_request(
        &self,
        id: &str,
        config: &Config,
        goal: &str,
        sink: &dyn Fn(&Value),
        stop: impl Future<Output = ()>,
    ) -> Result<String> {
        self.run_interaction(
            id,
            config,
            goal,
            Interaction {
                event: sink,
                working: None,
                revision: None,
            },
            stop,
        )
        .await
    }

    pub async fn run_interaction(
        &self,
        id: &str,
        config: &Config,
        goal: &str,
        interaction: Interaction<'_>,
        stop: impl Future<Output = ()>,
    ) -> Result<String> {
        let sink = interaction.event;
        storage::ensure(
            !goal.trim().is_empty() && goal.len() <= context::HARD && !goal.contains('\0'),
        )?;
        let node = runtime::node();
        let mut ws = Workspace::new(node.as_deref())?;
        storage::ensure(!(self.options.offline && self.options.full_access))?;
        ws.full_access = self.options.full_access;
        ws.ui = Some(ui::open(&self.profile)?);
        if !self.options.offline && !ws.full_access {
            #[cfg(target_os = "linux")]
            if node.is_some() {
                ws.enable_web()?;
            }
            #[cfg(not(target_os = "linux"))]
            ws.enable_web()?;
        }
        let connection = provider::Connection::open(
            config,
            self.options.effort,
            provider::Capabilities {
                web: ws.full_access || ws.web.is_some(),
                browser: browser_available(&ws),
                desktop: ws.full_access,
            },
        )?;
        connection.check(goal)?;
        let project = self.options.workspace.as_deref();
        let name = session_name(self.options.session.as_deref(), project)?;
        let mut session =
            session::Session::open_with_access(&self.profile, &name, project, ws.full_access)?;
        ws.work = session.work.clone();
        // A sandbox installation must never put an executable on the host PATH.
        ws.extensions = Some(workspace::ToolPaths::open(
            &self.profile,
            &ws.work,
            ws.full_access,
        )?);
        ws.persistent = true;
        let mut feed = Feed::observe(sink);
        feed.working = interaction.working;
        session.start(id, goal, &config.model, &feed, interaction.revision)?;
        feed.emit(json!({"kind":"session","name":name,"workspace":ws.work,"model":config.model,"partialContext":session.partial()}));
        let task = task::Task {
            ws,
            connection,
            profile: &self.profile,
            session: &name,
            model: &config.model,
            feed: &feed,
        };
        let result = tokio::select! {
            biased;
            _=stop=>Err(CANCELED),
            done=task.execute(goal,session.prior())=>done,
        };
        session.finish(&result, &feed)?;
        drop(session);
        result.map(|completed| {
            sink(&completed.event);
            completed.answer
        })
    }
}

fn browser_available(ws: &Workspace) -> bool {
    #[cfg(target_os = "macos")]
    if runtime::browsers().is_none() {
        return false;
    }
    ws.node.is_some() && browser::runtime().is_some()
}

/// This check never contacts the model or a public site.
pub async fn doctor(profile: &Profile) -> Result<Value> {
    let config = match Config::load(profile) {
        Ok(c) => {
            json!({"configured":true,"provider":c.provider,"model":c.model,"credentialReady":c.secret().is_ok(),"usesKey":c.has_auth()})
        }
        Err(e) if e == UNCONFIGURED => json!({"configured":false}),
        Err(e) => return Err(e),
    };
    let node = runtime::node();
    let ws = Workspace::new(node.as_deref())?;
    let probe = r#"set -e
printf 'bash %s\n' "$BASH_VERSION"
git --version
for name in rustc cargo node npm; do
    if command -v "$name" >/dev/null; then
        case "$name" in node|npm) printf '%s ' "$name" ;; esac
        "$name" --version
    fi
done"#;
    let shell = ws.bash_async(probe, Duration::from_secs(15)).await?;
    if !shell.success() {
        return Err(sandbox::shell::ISOLATION);
    }
    let browser = if browser_available(&ws) {
        ws.seed(
            "index.html",
            "<!DOCTYPE html><title>Check</title><p>Browser check</p>",
        )?;
        let plan = serde_json::from_value(
            json!({"screenshot":false,"actions":[{"action":"expect","value":"Browser check"}]}),
        )
        .map_err(|_| STORAGE)?;
        let report = browser::run(&ws, &plan).await;
        if report.is_ok_and(|r| {
            r.get("error").is_none() && r["completed"] == 1 && r["dom"]["text"] == "Browser check"
        }) {
            "ready"
        } else {
            "failed"
        }
    } else {
        "unavailable"
    };
    Ok(
        json!({"profile":profile.path(),"model":config,"sandbox":"ok","tools":shell.stdout.lines().collect::<Vec<_>>(),"browser":browser,"harness":harness::history(profile)?["revision"]}),
    )
}
