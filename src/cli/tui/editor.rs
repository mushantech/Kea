//! Keep offsets at grapheme boundaries, and measure the cursor in display
//! cells. Wrapped rows, history navigation and the viewport use the same map.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers as Mods};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Editor {
    pub text: String,
    pub cursor: usize,
    recall: Option<(usize, String)>,
}
#[derive(Debug)]
pub(super) struct Rows {
    pub starts: Vec<usize>,
    pub y: usize,
    pub x: usize,
}
fn cells(g: &str) -> usize {
    if g == "\t" { 4 } else { g.width() }
}
impl Editor {
    pub fn set(&mut self, text: String) {
        self.cursor = text.len();
        self.text = text;
        self.recall = None;
    }
    pub fn take(&mut self) -> String {
        self.cursor = 0;
        self.recall = None;
        std::mem::take(&mut self.text)
    }
    pub fn insert(&mut self, text: &str) {
        let clean =
            super::super::terminal::printable(&text.replace("\r\n", "\n").replace('\r', "\n"));
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
        // Combining marks may have joined across the insertion point.
        if self.cursor < self.text.len() {
            self.cursor = self
                .text
                .grapheme_indices(true)
                .find_map(|(i, _)| (i >= self.cursor).then_some(i))
                .unwrap_or(self.text.len());
        }
        self.recall = None;
    }
    fn prev(&self) -> usize {
        self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }
    fn next(&self) -> usize {
        self.cursor
            + self.text[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }
    fn previous_word(&self) -> usize {
        let before = self.text[..self.cursor].trim_end();
        before.trim_end_matches(|c: char| !c.is_whitespace()).len()
    }
    fn next_word(&self) -> usize {
        let after = self.text[self.cursor..]
            .trim_start()
            .trim_start_matches(|c: char| !c.is_whitespace());
        self.text.len() - after.len()
    }
    fn delete(&mut self, a: usize, b: usize) {
        self.text.replace_range(a..b, "");
        self.cursor = a;
        self.recall = None;
    }
    pub fn rows(&self, width: usize) -> Rows {
        let width = width.max(1);
        let mut starts = vec![0];
        let mut column = 0;
        for (i, g) in self.text.grapheme_indices(true) {
            if g == "\n" {
                starts.push(i + 1);
                column = 0;
                continue;
            }
            let n = cells(g);
            if column != 0 && column + n > width {
                starts.push(i);
                column = 0
            }
            column += n;
        }
        if column >= width {
            starts.push(self.text.len());
        }
        let y = starts.partition_point(|&i| i <= self.cursor) - 1;
        let x = self.text[starts[y]..self.cursor]
            .graphemes(true)
            .map(cells)
            .sum();
        Rows { starts, y, x }
    }
    pub fn row<'a>(&'a self, r: &Rows, i: usize) -> &'a str {
        let end = r.starts.get(i + 1).copied().unwrap_or(self.text.len());
        self.text[r.starts[i]..end].trim_end_matches('\n')
    }
    fn vertical(&mut self, up: bool, width: usize, history: &[String]) {
        let r = self.rows(width);
        if self.recall.is_none() && (up && r.y > 0 || !up && r.y + 1 < r.starts.len()) {
            let i = if up { r.y - 1 } else { r.y + 1 };
            let mut col = 0;
            let mut position = r.starts[i];
            for g in self.row(&r, i).graphemes(true) {
                col += cells(g);
                if col > r.x || col >= width {
                    break;
                }
                position += g.len();
            }
            self.cursor = position;
            return;
        }
        if history.is_empty() {
            return;
        }
        let (index, draft) = self
            .recall
            .take()
            .unwrap_or_else(|| (history.len(), self.text.clone()));
        let n = if up {
            index.saturating_sub(1)
        } else {
            (index + 1).min(history.len())
        };
        if let Some(text) = history.get(n) {
            self.set(text.clone());
            self.recall = Some((n, draft));
        } else {
            self.set(draft)
        }
    }
    pub fn edit(&mut self, key: KeyEvent, width: usize, history: &[String]) {
        let ctrl = key.modifiers.contains(Mods::CONTROL);
        let word = ctrl || key.modifiers.contains(Mods::ALT);
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| i + self.cursor);
        match key.code {
            KeyCode::Char('a') if ctrl => self.cursor = start,
            KeyCode::Char('e') if ctrl => self.cursor = end,
            KeyCode::Char('u') if ctrl => self.delete(start, self.cursor),
            KeyCode::Char('k') if ctrl => self.delete(self.cursor, end),
            KeyCode::Char('w') if ctrl => self.delete(self.previous_word(), self.cursor),
            KeyCode::Char('j') if ctrl => self.insert("\n"),
            KeyCode::Enter => self.insert("\n"),
            KeyCode::Home => self.cursor = start,
            KeyCode::End => self.cursor = end,
            KeyCode::Left => {
                self.cursor = if word {
                    self.previous_word()
                } else {
                    self.prev()
                }
            }
            KeyCode::Right => self.cursor = if word { self.next_word() } else { self.next() },
            KeyCode::Up => self.vertical(true, width, history),
            KeyCode::Down => self.vertical(false, width, history),
            KeyCode::Backspace => self.delete(
                if word {
                    self.previous_word()
                } else {
                    self.prev()
                },
                self.cursor,
            ),
            KeyCode::Delete => self.delete(
                self.cursor,
                if word { self.next_word() } else { self.next() },
            ),
            KeyCode::Char(c) if !word && !c.is_control() => self.insert(&c.to_string()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_width_emoji_paste_and_unsent_history() {
        let mut e = Editor::default();
        e.insert("a\t中");
        assert_eq!(e.rows(8).x, 7);
        assert_eq!(e.rows(5).x, 2);
        assert_eq!(e.take(), "a\t中");
        let key = |code| KeyEvent::new(code, Mods::NONE);
        e.insert("你a👨‍👩‍👧‍👦e\u{301}");
        let rows = e.rows(4);
        assert_eq!((rows.y, rows.x), (1, 3));
        for _ in 0..2 {
            e.edit(key(KeyCode::Backspace), 4, &[]);
        }
        assert_eq!(e.text, "你a");
        let history = vec!["older\nreply".to_owned()];
        e.edit(key(KeyCode::Up), 12, &history);
        assert_eq!(e.text, history[0]);
        e.edit(key(KeyCode::Down), 12, &history);
        assert_eq!(e.text, "你a");
        e.insert("\r\nnext\u{1b}[2J");
        assert_eq!(e.text, "你a\nnext[2J");
    }
}
