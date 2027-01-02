//! Adaptive chat viewport. Terminal defaults supply foreground and background
//! so the content stays readable in both light and dark profiles.
use super::{Access, App};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph},
};

pub(super) struct Theme {
    pub text: Style,
    pub strong: Style,
    pub muted: Style,
    pub line: Style,
    pub accent: Style,
    pub code: Style,
    pub ok: Style,
    pub warn: Style,
}
impl Theme {
    pub fn new() -> Self {
        let text = Style::default();
        let mono = std::env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty());
        let color = |index| {
            if mono {
                text
            } else {
                text.fg(Color::Indexed(index))
            }
        };
        Self {
            text,
            strong: text.bold(),
            muted: color(245),
            line: color(240),
            accent: color(38),
            code: color(73),
            ok: color(72),
            warn: color(203),
        }
    }
}

fn row(x: u16, y: u16, w: u16) -> Rect {
    Rect::new(x, y, w, 1)
}
fn pair(f: &mut Frame, area: Rect, left: Line, right: Line) {
    let n = right.width() as u16;
    if n + 2 < area.width {
        f.render_widget(left, row(area.x, area.y, area.width - n - 1));
        f.render_widget(right, row(area.right() - n, area.y, n));
    } else {
        f.render_widget(left, area)
    }
}
fn brand(f: &mut Frame, p: &Theme, c: Rect, y: u16) {
    let mark = [
        "██   ██  ███████   ▄███▄ ",
        "██ ▄█▀   ██       ██   ██",
        "████     █████    ███████",
        "██ ▀█▄   ██       ██   ██",
        "██   ██  ███████  ██   ██",
    ];
    // Each half-block is one pixel. Fall back to the wordmark for a
    // monochrome profile or a terminal too narrow for both.
    let bird = c.width >= 50 && p.accent.fg.is_some();
    let x = c.x + (c.width - if bird { 43 } else { 25 }) / 2;
    if bird {
        let pixels = [
            "       gyyyy   ",
            "      ggwwwwy  ",
            "     ggtwwhww  ",
            "     tgtwbbwtto",
            "     tttwwyyyo ",
            "    gggttyyy   ",
            "   ggttccttt   ",
            "   gttcccttt   ",
            "  ttccdccct    ",
            "  cddccccd     ",
            " ddddoo oo     ",
            "dd             ",
        ];
        let color = |b| {
            Color::Indexed(match b {
                b'g' => 78,
                b'y' => 221,
                b'w' => 230,
                b'b' => 17,
                b'h' => 24,
                b'o' => 209,
                b't' => 45,
                b'c' => 38,
                b'd' => 32,
                _ => unreachable!(),
            })
        };
        for (i, pair) in pixels.as_chunks::<2>().0.iter().enumerate() {
            let spans = pair[0]
                .bytes()
                .zip(pair[1].bytes())
                .map(|(a, b)| match (a, b) {
                    (b' ', b' ') => Span::raw(" "),
                    (b' ', b) => Span::styled("▄", p.text.fg(color(b))),
                    (a, b' ') => Span::styled("▀", p.text.fg(color(a))),
                    (a, b) => Span::styled("▀", p.text.fg(color(a)).bg(color(b))),
                });
            f.render_widget(Line::from_iter(spans), row(x, y + i as u16, 15));
        }
    }
    for (i, s) in mark.iter().enumerate() {
        let style = if i == 4 { p.accent } else { p.strong };
        f.render_widget(
            Line::styled(*s, style),
            row(x + if bird { 18 } else { 0 }, y + i as u16, 25),
        );
    }
}
pub(super) fn draw(f: &mut Frame, app: &mut App, p: &Theme) {
    let a = f.area();
    if a.width < 16 || a.height < 6 {
        f.render_widget(Paragraph::new("Resize to 16 × 6").style(p.warn), a);
        return;
    }
    let w = a
        .width
        .saturating_sub(if a.width < 50 { 2 } else { 6 })
        .min(104);
    let x = (a.width - w) / 2;
    let access = app.access.label();
    let danger = matches!(app.access, Access::Full | Access::Approve);
    let top = Line::from(vec![
        Span::styled("✦ ", p.accent),
        Span::styled(
            if app.work == kea::agent::Work::Persistent {
                "Kea · Persistent"
            } else {
                "Kea"
            },
            p.strong,
        ),
        Span::styled(format!("  /  {}", app.session), p.muted),
    ]);
    let right = Line::from(vec![
        Span::styled(if w > 62 { "⇧ Tab  " } else { "" }, p.muted),
        Span::styled(
            if danger {
                format!("! {access}")
            } else {
                access.to_owned()
            },
            if danger { p.warn.bold() } else { p.code },
        ),
    ]);
    pair(f, row(x, 0, w), top, right);
    if let Some(menu) = &app.menu {
        menu.render(f, p);
        return;
    }
    let empty = app.chat.prompts.is_empty();
    let cols = w.saturating_sub(7).max(1);
    app.width = cols.into();
    let rows = app.input.rows(app.width);
    let max_lines = ((a.height / 3).clamp(1, 8)).min(a.height.saturating_sub(5));
    let visible = rows.starts.len().min(max_lines.into()) as u16;
    let input_height = visible + 2;
    let center = empty && a.height >= 18 && w >= 30 && visible <= 3;
    let top_input = if center {
        (a.height / 2 + 2).min(a.height - input_height - 3)
    } else {
        a.height - input_height - 1
    };
    if center {
        brand(f, p, a, top_input - 8);
        f.render_widget(
            Line::styled(app.workspace.as_str(), p.muted).centered(),
            row(x, top_input - 2, w),
        );
    } else if !empty {
        let height = top_input.saturating_sub(3);
        app.page = height.saturating_sub(2).max(1).into();
        let (lines, offset) = app
            .chat
            .lines(p, w.into(), app.details, app.offset, height.into());
        app.offset = offset;
        f.render_widget(Paragraph::new(lines), Rect::new(x, 2, w, height));
    }
    let busy = app.active.is_some();
    let status = if !app.status.is_empty() {
        Line::styled(app.status.as_str(), p.warn)
    } else if app.offset > 0 {
        Line::styled(
            format!("↑  {} lines above latest   ·   Esc to follow", app.offset),
            p.code,
        )
    } else if let Some((_, started)) = &app.active {
        let spin = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let elapsed = started.elapsed();
        let mark = spin[(elapsed.as_millis() / 100 % 10) as usize];
        Line::from(vec![
            Span::styled(format!("{mark}  {}", app.chat.progress), p.accent),
            Span::styled(
                format!("   {}s  ·  Esc to stop", elapsed.as_secs()),
                p.muted,
            ),
        ])
    } else if app.details {
        Line::styled("Tool details expanded  ·  Ctrl+O to collapse", p.muted)
    } else {
        Line::styled(app.chat.stats.as_str(), p.muted)
    };
    f.render_widget(status, row(x + 1, top_input - 1, w - 2));
    let input = Rect::new(x, top_input, w, input_height);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(if danger { p.warn } else { p.accent });
    f.render_widget(block, input);
    let first = rows.y.saturating_sub(visible as usize - 1);
    let left = x + 4;
    for j in 0..visible {
        let i = first + j as usize;
        let y = top_input + j + 1;
        f.render_widget(
            Span::styled(if i == 0 { "›" } else { "·" }, p.accent.bold()),
            row(x + 2, y, 1),
        );
        let s = if app.input.text.is_empty() {
            Span::styled(
                if busy {
                    "Draft a follow-up…"
                } else if empty {
                    "What would you like to do?"
                } else {
                    "Message Kea…"
                },
                p.muted,
            )
        } else {
            Span::styled(app.input.row(&rows, i).replace('\t', "    "), p.text)
        };
        f.render_widget(s, row(left, y, cols));
    }
    let footer = top_input + input_height;
    let info = Line::from(vec![
        Span::styled(app.model.as_str(), p.text),
        Span::styled(
            format!("  ·  {}", format!("{:?}", app.effort).to_lowercase()),
            p.muted,
        ),
    ]);
    let hints = if w > 78 {
        " /  commands    Ctrl+J  newline    ↵  send"
    } else if w > 42 {
        " /  commands"
    } else {
        ""
    };
    pair(
        f,
        row(x + 1, footer, w - 2),
        info,
        Line::styled(hints, p.muted),
    );
    if center && w > 50 && footer + 3 < a.height {
        f.render_widget(
            Line::from(vec![
                Span::styled("/web", p.code),
                Span::styled("  Open in browser     ", p.muted),
                Span::styled("/model", p.code),
                Span::styled("  Switch model", p.muted),
            ])
            .centered(),
            row(x, footer + 3, w),
        );
    }
    f.set_cursor_position(Position::new(
        left + rows.x.min(cols.into()) as u16,
        top_input + 1 + (rows.y - first) as u16,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    #[test]
    fn layout_handles_chinese_resize_and_long_transcripts() {
        let mut app = App::default();
        app.chat.load(
            &serde_json::json!([{"request":"first","answer":"older text","status":"answered"}]),
            &serde_json::Value::Null,
        );
        app.input.insert("你好，测试🧑‍💻\nsecond line");
        app.model = "a".repeat(256);
        for (w, h) in [(1, 1), (16, 6), (32, 8), (40, 15), (80, 24), (140, 40)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| draw(f, &mut app, &Theme::new())).unwrap();
            app.palette();
            terminal.draw(|f| draw(f, &mut app, &Theme::new())).unwrap();
            app.menu = None;
        }
    }
}
