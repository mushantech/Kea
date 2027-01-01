//! One local conversation shared by the terminal and the browser. Subscribe
//! under the state lock so a reconnect never falls between history and live data.
use kea::{
    Profile,
    agent::{self, Agent, Effort, Options},
    config::{Config, Model},
    error::{BUSY, INVALID, Problem, Result, STORAGE},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, oneshot};

pub(super) type Events = broadcast::Receiver<Arc<Value>>;
pub(super) use kea::agent::request_id as id;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Access {
    Offline,
    #[default]
    Sandbox,
    Full,
}
impl Access {
    pub const ALL: [Self; 3] = [Self::Sandbox, Self::Offline, Self::Full];
    pub fn label(self) -> &'static str {
        match self {
            Self::Sandbox => "Sandbox",
            Self::Offline => "Offline tools",
            Self::Full => "Full access",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            Self::Sandbox => "Project files and personal UI. Public web via proxy.",
            Self::Offline => "Project files and personal UI. Only model requests go online.",
            Self::Full => {
                "Run as you. Local files, direct network and desktop. Tool results and requested screenshots go to your provider."
            }
        }
    }
}
struct Active {
    id: String,
    cancel: Option<oneshot::Sender<()>>,
    working: Option<Arc<Value>>,
    suffix: Option<Vec<Value>>,
}
struct State {
    history: Vec<Value>,
    access: Access,
    model: String,
    effort: Effort,
    active: Option<Active>,
    closed: bool,
}
struct Inner {
    profile: Profile,
    options: Options,
    session: String,
    state: Mutex<State>,
    events: broadcast::Sender<Arc<Value>>,
}
#[derive(Clone)]
pub(super) struct Live(Arc<Inner>);
impl Live {
    pub fn new(profile: Profile, mut options: Options) -> Result<Self> {
        if let Some(path) = &mut options.workspace {
            *path = path.canonicalize()?;
        }
        Self::from_saved(profile, options)
    }
    /// Library entries already have canonical paths. Preserve those exact paths
    /// even when a folder moves, so history remains available without rebinding it.
    pub fn from_saved(profile: Profile, options: Options) -> Result<Self> {
        let cfg = Config::load(&profile)?;
        let session =
            agent::session_name(options.session.as_deref(), options.workspace.as_deref())?;
        let mut history = agent::conversation(&profile, &session)?;
        let state = State {
            history: match history["history"].take() {
                Value::Array(v) => v,
                _ => return Err(STORAGE),
            },
            access: if options.offline {
                Access::Offline
            } else {
                Access::Sandbox
            },
            model: cfg.model,
            effort: options.effort,
            active: None,
            closed: false,
        };
        Ok(Self(Arc::new(Inner {
            profile,
            options,
            session,
            state: Mutex::new(state),
            events: broadcast::channel(512).0,
        })))
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn profile(&self) -> &Profile {
        &self.0.profile
    }
    pub fn name(&self) -> &str {
        &self.0.session
    }
    pub fn options(&self) -> &Options {
        &self.0.options
    }
    pub fn describe(&self, item: &mut agent::library::Chat) -> bool {
        let s = self.state();
        if let Some(prompt) = s.history.first().and_then(|e| e["request"].as_str()) {
            item.suggest(prompt);
        }
        if let Some(t) = s.history.last().and_then(|e| e["started_ms"].as_u64()) {
            item.updated = item.updated.max(t)
        }
        s.active.is_some()
    }
    pub fn refresh_model(&self, model: &str) {
        let mut s = self.state();
        if s.active.is_none() && s.model != model {
            s.model = model.to_owned();
            self.emit(self.settings(&s));
        }
    }
    fn settings(&self, s: &State) -> Value {
        json!({"kind":"settings","session":self.0.session,"workspace":self.0.options.workspace,
            "access":s.access,"effort":s.effort,"model":s.model})
    }
    fn snapshot(&self, s: &State) -> Value {
        let mut snapshot = self.settings(s);
        snapshot["kind"] = json!("snapshot");
        snapshot["history"] = json!(s.history);
        snapshot["active"] = json!(s.active.as_ref().map(|r| &r.id));
        snapshot
    }
    pub fn subscribe(&self) -> (Value, Events) {
        let s = self.state();
        (self.snapshot(&s), self.0.events.subscribe())
    }
    pub fn context(&self) -> Result<Value> {
        let s = self.state();
        if let Some(live) = s.active.as_ref().and_then(|a| a.working.clone()) {
            drop(s);
            return Ok((*live).clone());
        }
        let mut data = agent::working_context(self.profile(), self.name())?;
        data["active"] = json!(s.active.as_ref().map(|a| &a.id));
        Ok(data)
    }
    pub fn set_context(&self, edit: agent::ContextChange) -> Result<Value> {
        let state = self.state();
        if state.active.is_some() || state.closed {
            return Err(BUSY);
        }
        let receipt = agent::set_context(self.profile(), self.name(), edit)?;
        self.emit(json!({"kind":"contextChanged","receipt":receipt}));
        Ok(receipt)
    }
    fn working(&self, id: &str, mut data: Value) {
        if let Some(active) = self.state().active.as_mut().filter(|a| a.id == id) {
            data["active"] = json!(id);
            data["session"] = json!(self.name());
            active.working = Some(Arc::new(data));
        }
    }
    pub fn read(&self, original: bool) -> Result<Value> {
        let s = self.state();
        if !original {
            return Ok(self.snapshot(&s));
        }
        let mut out = agent::history(self.profile(), self.name())?;
        if let Some(entry) = s.history.last().filter(|_| s.active.is_some()) {
            let rows = out["history"].as_array_mut().ok_or(STORAGE)?;
            if let Some(saved) = rows.last_mut().filter(|e| e["id"] == entry["id"]) {
                *saved = entry.clone();
            } else {
                rows.push(entry.clone())
            }
        }
        out["active"] = json!(s.active.as_ref().map(|a| &a.id));
        out["path"] = json!(s.history.iter().map(|e| &e["id"]).collect::<Vec<_>>());
        Ok(out)
    }
    fn emit(&self, event: Value) {
        let _ = self.0.events.send(Arc::new(event));
    }
    pub fn configure(&self, access: Option<Access>, effort: Option<Effort>) -> Result<()> {
        let mut s = self.state();
        if s.active.is_some() || s.closed {
            return Err(BUSY);
        }
        if let Some(a) = access {
            s.access = a;
        }
        if let Some(e) = effort {
            s.effort = e;
        }
        self.emit(self.settings(&s));
        Ok(())
    }
    pub async fn models(&self) -> Result<Vec<Model>> {
        Config::load(self.profile())?.models().await
    }
    pub fn select(&self, model: &Model) -> Result<()> {
        let mut s = self.state();
        if s.active.is_some() || s.closed {
            return Err(BUSY);
        }
        let mut cfg = Config::load(self.profile())?;
        if cfg.model != s.model {
            return Err(BUSY);
        }
        cfg.check_prompt(&model.id)?;
        cfg.model = model.id.clone();
        if cfg.provider != kea::config::Provider::Chat && model.max_output.is_some() {
            cfg.max_output = model.max_output;
        }
        cfg.save(self.profile())?;
        s.model = cfg.model;
        self.emit(self.settings(&s));
        Ok(())
    }
    pub fn start(&self, id: String, request: String, expected: Access) -> Result<()> {
        self.submit(id, request, expected, None)
    }
    pub fn submit(
        &self,
        id: String,
        request: String,
        expected: Access,
        revision: Option<agent::Revision>,
    ) -> Result<()> {
        if id.len() != 32
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || request.trim().is_empty()
            || request.len() > 32 * 1024 * 1024
            || request.contains('\0')
        {
            return Err(INVALID);
        }
        let mut s = self.state();
        let cfg = Config::load(self.profile())?;
        cfg.check_prompt(&request)?;
        if let Some(entry) = s.history.iter().find(|entry| entry["id"] == id) {
            return if entry["request"] == request
                && entry["replaces"].as_str() == revision.as_ref().map(|r| r.at.as_str())
                && entry["base"].as_str() == revision.as_ref().map(|r| r.head.as_str())
            {
                Ok(())
            } else {
                Err(INVALID)
            };
        }
        if s.active.is_some() || s.closed {
            return Err(BUSY);
        }
        // The UI may have missed a concurrent change from a different tab.
        // Validate the mode in the same critical section that starts the run.
        if s.access != expected {
            return Err(Problem(
                reqwest::StatusCode::CONFLICT,
                "Permissions changed. Check the current mode and send again.",
            ));
        }
        if let Some(path) = &self.0.options.workspace
            && (!path.is_dir() || path.canonicalize().as_ref().ok() != Some(path))
        {
            return Err(Problem(
                reqwest::StatusCode::CONFLICT,
                "Project folder unavailable. Restore the original folder or open a new one.",
            ));
        }
        let mut options = self.0.options.clone();
        options.effort = s.effort;
        options.full_access = s.access == Access::Full;
        options.offline = s.access == Access::Offline;
        if cfg.model != s.model {
            s.model.clone_from(&cfg.model);
            self.emit(self.settings(&s));
        }
        let suffix = if let Some(rev) = revision.as_ref() {
            if s.history.last().is_none_or(|e| e["id"] != rev.head) {
                return Err(agent::STALE);
            }
            let index = s
                .history
                .iter()
                .position(|e| e["id"] == rev.at)
                .ok_or(agent::STALE)?;
            Some(s.history.split_off(index))
        } else {
            None
        };
        let (stop, mut stopped) = oneshot::channel();
        s.active = Some(Active {
            id: id.clone(),
            cancel: Some(stop),
            working: None,
            suffix,
        });
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let mut entry = json!({"id":id,"started_ms":started,"status":"running","request":request,"events":[],"model":s.model,"access":s.access});
        if let Some(rev) = revision.as_ref() {
            entry["replaces"] = json!(rev.at);
            entry["base"] = json!(rev.head);
            s.history.push(entry);
            self.emit(self.snapshot(&s));
        } else {
            s.history.push(entry.clone());
            entry["kind"] = json!("start");
            self.emit(entry);
        }
        drop(s);
        let live = self.clone();
        // The agent's callbacks and harness need not be Send. Blocking local
        // compiler work never freezes either frontend or their cancellation UI.
        let launched = std::thread::Builder::new()
            .name("kea-request".into())
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
                        let rt = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()?;
                        let agent = Agent::new(live.0.profile.clone(), options);
                        let completed = std::cell::RefCell::new(None);
                        let answer = rt.block_on(agent.run_interaction(
                            &id,
                            &cfg,
                            &request,
                            agent::Interaction {
                                event: &|event| {
                                    if event["kind"] == "completed" {
                                        *completed.borrow_mut() = Some(event.clone());
                                    } else {
                                        live.observe(event.clone(), None)
                                    }
                                },
                                working: Some(&|data| live.working(&id, data)),
                                revision: revision.as_ref(),
                            },
                            async {
                                let _ = (&mut stopped).await;
                            },
                        ))?;
                        live.observe(completed.into_inner().ok_or(STORAGE)?, Some(answer));
                        Ok(())
                    }))
                    .unwrap_or(Err(STORAGE));
                if let Err(e) = result {
                    live.fail(e);
                }
            });
        if launched.is_err() {
            self.fail(STORAGE);
        }
        Ok(())
    }
    fn fail(&self, e: Problem) {
        self.observe(
            json!({"kind":"error","code":e.0.as_u16(),"message":e.1}),
            None,
        );
    }
    fn observe(&self, event: Value, answer: Option<String>) {
        let mut s = self.state();
        let Some(entry) = s.history.last_mut() else {
            return;
        };
        if event["kind"] == "session" && event["partialContext"] == true {
            entry["partialContext"] = json!(true);
        }
        match event["kind"].as_str() {
            Some("completed") => {
                entry["status"] = json!("answered");
                entry["stats"] = event.clone();
                entry["answer"] = json!(answer);
                s.active = None;
            }
            Some("error") => {
                entry["status"] = json!("failed");
                entry["message"] = event["message"].clone();
                let committed = entry["events"]
                    .as_array()
                    .is_some_and(|events| events.iter().any(|e| e["kind"] == "session"));
                let old = s.active.take().and_then(|a| a.suffix);
                if old.is_some() || !committed {
                    let failed = s.history.pop();
                    s.history.extend(old.unwrap_or_default());
                    if committed {
                        s.history.extend(failed);
                    } else if let Ok(mut journal) = agent::conversation(self.profile(), self.name())
                        && let Value::Array(history) = journal["history"].take()
                    {
                        s.history = history;
                    }
                    self.emit(event);
                    self.emit(self.snapshot(&s));
                    return;
                }
            }
            _ => {
                if let Some(events) = entry["events"].as_array_mut() {
                    agent::append_event(events, event.clone())
                }
            }
        }
        self.emit(event);
    }
    pub fn stop(&self, id: &str) -> Result<()> {
        let mut state = self.state();
        let active = state
            .active
            .as_mut()
            .filter(|a| a.id == id)
            .ok_or(INVALID)?;
        if let Some(cancel) = active.cancel.take() {
            let _ = cancel.send(());
        }
        Ok(())
    }
    pub fn close(&self) {
        let mut s = self.state();
        s.closed = true;
        if let Some(cancel) = s.active.as_mut().and_then(|a| a.cancel.take()) {
            let _ = cancel.send(());
        }
    }
    pub async fn shutdown(&self) {
        let mut events = self.0.events.subscribe();
        self.close();
        while self.state().active.is_some() {
            let _ = events.recv().await;
        }
    }
}
