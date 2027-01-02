//! Shared searchable picker for setup, settings and slash commands.
use super::{Theme, editor::Editor, screen::Screen};
use kea::{
    config::Model,
    error::{CANCELED, Result},
};
use ratatui::{
    Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    layout::{Position, Rect},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear},
};
use std::io::{self, IsTerminal};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Commands,
    Access,
    Work,
    Effort,
    Model,
    Help,
}
pub(super) struct Menu {
    pub kind: Kind,
    pub title: &'static str,
    pub entries: Vec<(String, String)>,
    pub search: Editor,
    pub index: usize,
    pub slash: bool,
}
impl Menu {
    pub fn new(
        kind: Kind,
        title: &'static str,
        entries: Vec<(String, String)>,
        index: usize,
    ) -> Self {
        Self {
            kind,
            title,
            entries,
            search: Editor::default(),
            slash: false,
            index,
        }
    }
    pub fn models(items: &[Model], index: usize) -> Self {
        Self::new(
            Kind::Model,
            "Select model",
            items
                .iter()
                .map(|m| {
                    (
                        m.id.clone(),
                        m.max_output.map(|n| format!("{n} out")).unwrap_or_default(),
                    )
                })
                .collect(),
            index,
        )
    }
    pub fn filter(&self) -> Vec<usize> {
        let text = self.search.text.to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.0.to_lowercase().contains(&text))
            .map(|(i, _)| i)
            .collect()
    }
    pub fn selected(&self) -> Option<usize> {
        self.filter().get(self.index).copied()
    }
    pub fn step(&mut self, up: bool) {
        let n = self.filter().len().max(1);
        self.index = if up {
            (self.index + n - 1) % n
        } else {
            (self.index + 1) % n
        };
    }
    pub fn fits(&self, width: u16, height: u16) -> bool {
        if self.kind == Kind::Access {
            width >= 26 && height >= 9
        } else {
            width >= 18 && height >= 8
        }
    }
    pub fn render(&self, f: &mut Frame, p: &Theme) {
        let a = f.area();
        let filter = self.filter();
        let searchable = matches!(self.kind, Kind::Model | Kind::Commands);
        if !self.fits(a.width, a.height) {
            f.render_widget(
                ratatui::widgets::Paragraph::new("Resize to see choices. Esc goes back.")
                    .style(p.warn)
                    .wrap(ratatui::widgets::Wrap { trim: true }),
                a,
            );
            return;
        }
        let width = a.width.saturating_sub(4).clamp(8, 74);
        let inner = width.saturating_sub(6);
        let extra = if searchable { 2 } else { 0 };
        let detail = if self.kind == Kind::Access { 4 } else { 0 };
        let n = (filter.len().clamp(1, 10) as u16)
            .min(a.height.saturating_sub(extra + detail + 5).max(1));
        let height = (n + extra + detail + 5).min(a.height);
        let area = Rect::new(
            (a.width - width) / 2,
            (a.height - height) / 2,
            width,
            height,
        );
        f.render_widget(Clear, area);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(p.line);
        f.render_widget(block, area);
        let row = |i: u16| {
            Rect::new(area.x + 3, area.y + i, inner, 1)
                .intersection(area.inner(ratatui::layout::Margin::new(1, 1)))
        };
        f.render_widget(
            Line::from(vec![
                Span::styled(self.title, p.strong),
                Span::styled(format!("   {}", filter.len()), p.muted),
            ]),
            row(1),
        );
        if searchable {
            let display = self.search.text.as_str();
            let cursor = display[..self.search.cursor].width() as u16;
            let hint = if display.is_empty() {
                "Type to filter…"
            } else {
                display
            };
            f.render_widget(
                Line::from(vec![
                    Span::styled("› ", p.accent),
                    Span::styled(hint, if display.is_empty() { p.muted } else { p.text }),
                ]),
                row(3),
            );
            if row(3).height > 0 {
                f.set_cursor_position(Position::new(
                    area.x + 3 + (2 + cursor).min(inner.saturating_sub(1)),
                    area.y + 3,
                ));
            }
        }
        let first = self.index.saturating_sub(n as usize - 1);
        for (i, &k) in filter.iter().skip(first).take(n as usize).enumerate() {
            let chosen = i + first == self.index;
            let (name, desc) = &self.entries[k];
            let mut parts = vec![
                Span::styled(if chosen { "› " } else { "  " }, p.accent),
                Span::styled(name, if chosen { p.accent.bold() } else { p.text }),
            ];
            if detail == 0 && !desc.is_empty() {
                let gap = if self.kind == Kind::Model {
                    2
                } else {
                    16usize.saturating_sub(name.width()).max(2)
                };
                parts.push(Span::styled(format!("{}{desc}", " ".repeat(gap)), p.muted));
            }
            f.render_widget(Line::from(parts), row(2 + extra + i as u16));
        }
        if filter.is_empty() {
            f.render_widget(Span::styled("No matches", p.muted), row(2 + extra))
        }
        if detail > 0
            && let Some(i) = self.selected()
        {
            let r = Rect::new(area.x + 3, area.y + 3 + n, inner, detail - 1)
                .intersection(area.inner(ratatui::layout::Margin::new(1, 1)));
            f.render_widget(
                ratatui::widgets::Paragraph::new(self.entries[i].1.as_str())
                    .style(if i == 2 { p.warn } else { p.muted })
                    .wrap(ratatui::widgets::Wrap { trim: true }),
                r,
            );
        }
        f.render_widget(
            Span::styled(
                if self.kind == Kind::Help {
                    "Esc  Close"
                } else {
                    "↑↓  Move    Enter  Select    Esc  Back"
                },
                p.muted,
            ),
            row(height - 2),
        );
    }
}

pub(in crate::cli) fn pick_model(models: &[Model], current: usize) -> Result<usize> {
    if !super::supported() || !io::stderr().is_terminal() {
        for (n, item) in models.iter().enumerate() {
            eprintln!("  {}  {}", n + 1, item.id)
        }
        loop {
            let value = super::super::terminal::line(&format!("Select number [{}]", current + 1))?
                .ok_or(CANCELED)?;
            if value.is_empty() {
                return Ok(current);
            }
            if let Ok(n) = value.parse::<usize>()
                && (1..=models.len()).contains(&n)
            {
                return Ok(n - 1);
            }
        }
    }
    let mut menu = Menu::models(models, current);
    let mut screen = Screen::open()?;
    let theme = Theme::new();
    loop {
        screen.terminal.draw(|frame| menu.render(frame, &theme))?;
        match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                KeyCode::Esc => return Err(CANCELED),
                KeyCode::Char('c' | 'd') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Err(CANCELED);
                }
                KeyCode::Enter => {
                    let (w, h) = ratatui::crossterm::terminal::size()?;
                    if menu.fits(w, h)
                        && let Some(i) = menu.selected()
                    {
                        return Ok(i);
                    }
                }
                KeyCode::Up => menu.step(true),
                KeyCode::Down | KeyCode::Tab => menu.step(false),
                _ => {
                    menu.search.edit(k, 60, &[]);
                    menu.index = 0;
                }
            },
            Event::Paste(value) => {
                menu.search.insert(value.trim());
                menu.index = 0;
            }
            _ => {}
        }
    }
}
