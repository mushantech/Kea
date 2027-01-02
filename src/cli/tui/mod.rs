//! Interactive presentation. The operator owns access changes, and the
//! room owns execution. Redirected commands never enter terminal raw mode.
mod editor;
mod panel;
mod screen;
mod transcript;
mod view;
use super::{
    live::{self, Access, Live},
    terminal::printable,
    web::Server,
};
use clap::ValueEnum;
use editor::Editor;
use kea::{
    agent::{Effort, Work},
    config::Model,
    error::{Result, STORAGE},
};
pub(super) use panel::pick_model;
use panel::{Kind, Menu};
use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers as Mods,
};
use serde_json::Value;
use std::{
    io::{self, IsTerminal},
    time::{Duration, Instant},
};
use tokio::{
    runtime::Handle,
    sync::{broadcast::error::TryRecvError, oneshot},
};
use transcript::Transcript;
use view::Theme;

pub(super) fn supported() -> bool {
    io::stdout().is_terminal()
        && std::env::var("TERM").is_ok_and(|term| term != "dumb" && !term.is_empty())
}

const COMMANDS: &[(&str, &str)] = &[
    ("/permissions", "Choose file, network and desktop access"),
    ("/model", "Switch models from your provider"),
    ("/work", "Choose Standard or Persistent work"),
    ("/resume", "Resume interrupted persistent work"),
    ("/effort", "Set reasoning effort"),
    ("/web", "Open this chat in your browser"),
    ("/tools", "Expand or collapse tool results"),
    ("/help", "Keyboard shortcuts"),
    ("/exit", "Close this local session"),
];

#[derive(Default)]
struct App {
    session: String,
    workspace: String,
    model: String,
    effort: Effort,
    access: Access,
    work: Work,
    active: Option<(String, Instant)>,
    chat: Transcript,
    input: Editor,
    menu: Option<Menu>,
    models: Vec<Model>,
    pending: Option<oneshot::Receiver<Result<Vec<Model>>>>,
    server: Option<Server>,
    status: String,
    offset: usize,
    page: usize,
    width: usize,
    details: bool,
    exit: bool,
    quit_armed: bool,
    local_send: Option<(String, String)>,
}
impl App {
    fn receive(&mut self, e: &Value) {
        match e["kind"].as_str() {
            Some("snapshot" | "settings") => {
                self.session = printable(e["session"].as_str().unwrap_or_default());
                self.workspace = printable(e["workspace"].as_str().unwrap_or("Private workspace"));
                self.model = printable(e["model"].as_str().unwrap_or_default());
                self.effort = serde_json::from_value(e["effort"].clone()).unwrap_or_default();
                self.work = serde_json::from_value(e["work"].clone()).unwrap_or_default();
                self.access = serde_json::from_value(e["access"].clone()).unwrap_or_default();
                if e["kind"] == "snapshot" {
                    self.chat.load(&e["history"], &e["active"]);
                    self.active = e["active"]
                        .as_str()
                        .map(|id| (id.to_owned(), Instant::now()));
                }
            }
            Some("start") => {
                self.chat
                    .begin(printable(e["request"].as_str().unwrap_or_default()));
                self.active = Some((
                    e["id"].as_str().unwrap_or_default().to_owned(),
                    Instant::now(),
                ));
                self.offset = 0;
                self.status.clear();
            }
            Some("completed" | "error") => {
                self.chat.event(e);
                if let Some((id, prompt)) = self.local_send.take()
                    && self.active.as_ref().is_some_and(|r| r.0 == id)
                    && e["kind"] == "error"
                    && self.input.text.is_empty()
                {
                    self.input.set(prompt);
                }
                self.active = None;
            }
            _ => self.chat.event(e),
        }
    }
    fn quit(&mut self) {
        if !self.quit_armed && (self.active.is_some() || !self.input.text.is_empty()) {
            self.quit_armed = true;
            self.status =
                "Press Ctrl+D again to close and discard unsent text. Esc goes back.".into();
        } else {
            self.exit = true;
        }
    }
    fn stop(&mut self, room: &Live) -> Result<()> {
        if let Some((id, _)) = &self.active {
            room.stop(id)?;
            self.chat.progress = "Stopping".into();
        }
        Ok(())
    }
    fn command(&mut self, cmd: &str, room: &Live) -> Result<()> {
        let menu = match cmd {
            "/quit" | "/exit" => {
                self.quit();
                return Ok(());
            }
            "/permissions" => Menu::new(
                Kind::Access,
                "Permissions  ·  This session",
                Access::ALL
                    .iter()
                    .map(|a| (a.label().to_owned(), a.detail().to_owned()))
                    .collect(),
                Access::ALL
                    .iter()
                    .position(|a| *a == self.access)
                    .unwrap_or(0),
            ),
            "/work" => Menu::new(
                Kind::Work,
                "Work mode",
                vec![
                    ("Standard".into(), "Respond when the agent finishes.".into()),
                    (
                        "Persistent".into(),
                        "Verify the goal and continue. Extra model calls use credits.".into(),
                    ),
                ],
                usize::from(self.work == Work::Persistent),
            ),
            "/resume" => {
                let data = room.read(false)?;
                let from = data["history"]
                    .as_array()
                    .and_then(|h| h.last())
                    .and_then(|e| e["id"].as_str())
                    .ok_or(kea::error::INVALID)?;
                return room.resume(live::id()?, from.to_owned(), self.access);
            }
            "/effort" => Menu::new(
                Kind::Effort,
                "Reasoning effort",
                Effort::value_variants()
                    .iter()
                    .map(|e| {
                        (
                            format!("{e:?}"),
                            if *e == Effort::Auto {
                                "Provider default".into()
                            } else {
                                String::new()
                            },
                        )
                    })
                    .collect(),
                Effort::value_variants()
                    .iter()
                    .position(|e| *e == self.effort)
                    .unwrap_or(0),
            ),
            "/model" => {
                if self.pending.is_none() {
                    let room = room.clone();
                    let (tx, rx) = oneshot::channel();
                    self.pending = Some(rx);
                    self.status = "Loading models…  Esc to cancel".into();
                    Handle::current().spawn(async move {
                        let _ = tx.send(room.models().await);
                    });
                }
                return Ok(());
            }
            "/web" => {
                if self.server.is_none() {
                    self.server =
                        Some(Handle::current().block_on(Server::start(room.clone(), 0, false))?);
                }
                let server = self.server.as_ref().ok_or(STORAGE)?;
                let _ = server.open();
                self.status = format!("Web chat   {}", server.url);
                return Ok(());
            }
            "/tools" => {
                self.details = !self.details;
                return Ok(());
            }
            "/help" => Menu::new(
                Kind::Help,
                "Keyboard shortcuts",
                [
                    ("Enter", "Send"),
                    ("Ctrl+J", "New line"),
                    ("↑ / ↓", "Edit or recall previous input"),
                    ("Shift+Tab", "Permissions"),
                    ("Ctrl+P", "Commands"),
                    ("Ctrl+O", "Toggle tool details"),
                    ("PgUp / PgDn", "Read transcript"),
                    ("Esc", "Close menu or stop work"),
                    ("Ctrl+D", "Quit"),
                ]
                .into_iter()
                .map(|(a, b)| (a.into(), b.into()))
                .collect(),
                0,
            ),
            _ => {
                self.status = "Unknown command. Use // to send a literal slash.".into();
                return Ok(());
            }
        };
        self.menu = Some(menu);
        Ok(())
    }
    fn poll_models(&mut self) -> bool {
        let Some(rx) = &mut self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok(Ok(items)) => {
                let current = items.iter().position(|m| m.id == self.model).unwrap_or(0);
                self.menu = Some(Menu::models(&items, current));
                self.models = items;
                self.status.clear();
            }
            Err(oneshot::error::TryRecvError::Empty) => return false,
            _ => {
                self.status = "Could not load /models. Check the connection or run kea init.".into()
            }
        }
        self.pending = None;
        true
    }
    fn accept(&mut self, room: &Live) -> Result<()> {
        let Some(menu) = self.menu.take() else {
            return Ok(());
        };
        let Some(i) = menu.selected() else {
            self.menu = Some(menu);
            return Ok(());
        };
        match menu.kind {
            Kind::Commands => self.command(&menu.entries[i].0, room),
            Kind::Help => Ok(()),
            Kind::Model => room.select(&self.models[i]),
            Kind::Access => room.configure(Some(Access::ALL[i]), None),
            Kind::Work => room.set_work(if i == 0 {
                Work::Standard
            } else {
                Work::Persistent
            }),
            Kind::Effort => room.configure(None, Some(Effort::value_variants()[i])),
        }
    }
    fn send(&mut self, room: &Live) -> Result<()> {
        if self.input.text.trim().is_empty() {
            return Ok(());
        }
        if COMMANDS.iter().any(|(s, _)| *s == self.input.text.trim())
            || self.input.text.trim() == "/quit"
        {
            let command = self.input.take();
            return self.command(command.trim(), room);
        }
        let id = live::id()?;
        let text = self
            .input
            .text
            .strip_prefix("//")
            .map(|s| format!("/{s}"))
            .unwrap_or_else(|| self.input.text.clone());
        if let Some((active, _)) = &self.active {
            room.steer(active, &id, &text, self.access)?;
            self.input.take();
            return Ok(());
        }
        room.start(id.clone(), text, self.access)?;
        self.local_send = Some((id, self.input.take()));
        Ok(())
    }
    fn palette(&mut self) {
        self.menu = Some(Menu::new(
            Kind::Commands,
            "Commands",
            COMMANDS
                .iter()
                .map(|(a, b)| ((*a).into(), (*b).into()))
                .collect(),
            0,
        ));
    }
    fn literal_path(&mut self) {
        if let Some(menu) = &self.menu
            && menu.slash
            && (menu.search.text.starts_with('/') || menu.filter().is_empty())
        {
            let text = format!("/{}", menu.search.text);
            self.menu = None;
            self.input.set(text);
        }
    }
    fn key(&mut self, k: KeyEvent, room: &Live) -> Result<()> {
        let ctrl = k.modifiers.contains(Mods::CONTROL);
        let c = k.code;
        if !matches!(c,KeyCode::Char('c'|'d') if ctrl) {
            self.quit_armed = false;
        }
        self.status.clear();
        if let Some(menu) = &mut self.menu {
            match c {
                KeyCode::Esc => self.menu = None,
                KeyCode::Char('c' | 'd') if ctrl => self.menu = None,
                KeyCode::Up | KeyCode::BackTab => menu.step(true),
                KeyCode::Down | KeyCode::Tab => menu.step(false),
                KeyCode::Enter => {
                    let (w, h) = ratatui::crossterm::terminal::size()?;
                    if menu.fits(w, h) {
                        self.accept(room)?;
                    }
                }
                KeyCode::Backspace
                    if menu.kind == Kind::Commands && menu.search.text.is_empty() =>
                {
                    self.menu = None
                }
                _ if matches!(menu.kind, Kind::Model | Kind::Commands) => {
                    menu.search.edit(k, 60, &[]);
                    menu.index = 0;
                    self.literal_path();
                }
                _ => (),
            }
            return Ok(());
        }
        match c {
            KeyCode::Esc if self.pending.is_some() => self.pending = None,
            KeyCode::Esc if self.offset > 0 => self.offset = 0,
            KeyCode::Esc => self.stop(room)?,
            KeyCode::Char('c') if ctrl && self.active.is_some() => self.stop(room)?,
            KeyCode::Char('c' | 'd') if ctrl => self.quit(),
            KeyCode::Char('p') if ctrl => self.palette(),
            KeyCode::Char('o') if ctrl => self.details = !self.details,
            KeyCode::BackTab => self.command("/permissions", room)?,
            KeyCode::Char('/') if self.input.text.is_empty() => {
                self.palette();
                if let Some(m) = &mut self.menu {
                    m.slash = true;
                }
            }
            KeyCode::PageUp => self.offset = self.offset.saturating_add(self.page.max(1)),
            KeyCode::PageDown => self.offset = self.offset.saturating_sub(self.page.max(1)),
            KeyCode::End if ctrl => self.offset = 0,
            KeyCode::Enter if k.modifiers == Mods::NONE => self.send(room)?,
            _ => self.input.edit(k, self.width, &self.chat.prompts),
        }
        Ok(())
    }
    fn paste(&mut self, s: &str) {
        if let Some(menu) = self.menu.as_mut() {
            if matches!(menu.kind, Kind::Commands | Kind::Model) {
                menu.search.insert(if menu.slash { s } else { s.trim() });
                menu.index = 0;
                self.literal_path();
            }
        } else {
            self.input.insert(s);
        }
    }
}
pub(super) fn run(room: Live) -> Result<()> {
    let mut screen = screen::Screen::open()?;
    let mut app = App::default();
    let (snapshot, mut rx) = room.subscribe();
    app.receive(&snapshot);
    drop(snapshot);
    let p = Theme::new();
    let mut dirty = true;
    while !app.exit {
        for _ in 0..512 {
            match rx.try_recv() {
                Ok(e) => app.receive(&e),
                Err(TryRecvError::Lagged(_)) => {
                    let (snapshot, new) = room.subscribe();
                    app.receive(&snapshot);
                    rx = new;
                }
                Err(_) => break,
            }
            dirty = true;
        }
        dirty |= app.poll_models();
        if dirty || app.active.is_some() {
            screen.terminal.draw(|f| view::draw(f, &mut app, &p))?;
            dirty = false;
        }
        if event::poll(Duration::from_millis(if app.active.is_some() {
            32
        } else {
            70
        }))? {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if let Err(e) = app.key(k, &room) {
                        app.status = e.to_string()
                    }
                }
                Event::Paste(s) => app.paste(&s),
                _ => (),
            }
            dirty = true;
        }
    }
    if let Some(server) = app.server.take() {
        Handle::current().block_on(server.shutdown());
    }
    Ok(())
}
