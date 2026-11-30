use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::UnicodeWidthChar;

#[derive(Default)]
pub struct Editor {
    text: String,
    cursor: usize,
}

impl Editor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn set(&mut self, text: &str) {
        self.text = text.to_string();
        self.cursor = self.text.len();
    }

    pub fn take(&mut self) -> String {
        self.cursor = 0;
        std::mem::take(&mut self.text)
    }

    pub fn insert(&mut self, s: &str) {
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    fn prev_boundary(&self, i: usize) -> usize {
        self.text[..i]
            .char_indices()
            .next_back()
            .map(|(p, _)| p)
            .unwrap_or(0)
    }

    fn next_boundary(&self, i: usize) -> usize {
        self.text[i..]
            .chars()
            .next()
            .map(|c| i + c.len_utf8())
            .unwrap_or(i)
    }

    fn line_start(&self, i: usize) -> usize {
        self.text[..i].rfind('\n').map(|p| p + 1).unwrap_or(0)
    }

    fn line_end(&self, i: usize) -> usize {
        self.text[i..]
            .find('\n')
            .map(|p| i + p)
            .unwrap_or(self.text.len())
    }

    fn column(&self, i: usize) -> usize {
        self.text[self.line_start(i)..i].chars().count()
    }

    fn at_column(&self, start: usize, col: usize) -> usize {
        let end = self.line_end(start);
        self.text[start..end]
            .char_indices()
            .nth(col)
            .map(|(p, _)| start + p)
            .unwrap_or(end)
    }

    pub fn handle(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('w') if ctrl => {
                let mut i = self.cursor;
                while i > 0 && self.text[..i].ends_with(char::is_whitespace) {
                    i = self.prev_boundary(i);
                }
                while i > 0 && !self.text[..i].ends_with(char::is_whitespace) {
                    i = self.prev_boundary(i);
                }
                self.text.replace_range(i..self.cursor, "");
                self.cursor = i;
            }
            KeyCode::Char('u') if ctrl => {
                let start = self.line_start(self.cursor);
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(self.cursor),
            KeyCode::Char('e') if ctrl => self.cursor = self.line_end(self.cursor),
            KeyCode::Char(c) if !ctrl => {
                let mut buf = [0u8; 4];
                self.insert(c.encode_utf8(&mut buf));
            }
            KeyCode::Tab => self.insert("    "),
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    let p = self.prev_boundary(self.cursor);
                    self.text.replace_range(p..self.cursor, "");
                    self.cursor = p;
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.text.len() {
                    let n = self.next_boundary(self.cursor);
                    self.text.replace_range(self.cursor..n, "");
                }
            }
            KeyCode::Left => self.cursor = self.prev_boundary(self.cursor),
            KeyCode::Right => self.cursor = self.next_boundary(self.cursor),
            KeyCode::Home => self.cursor = self.line_start(self.cursor),
            KeyCode::End => self.cursor = self.line_end(self.cursor),
            KeyCode::Up => {
                let start = self.line_start(self.cursor);
                if start > 0 {
                    let col = self.column(self.cursor);
                    let prev = self.line_start(start - 1);
                    self.cursor = self.at_column(prev, col);
                }
            }
            KeyCode::Down => {
                let end = self.line_end(self.cursor);
                if end < self.text.len() {
                    let col = self.column(self.cursor);
                    self.cursor = self.at_column(end + 1, col);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn layout(&self, width: usize) -> (Vec<String>, (usize, usize)) {
        let width = width.max(1);
        let mut rows = vec![];
        let mut cursor = (0, 0);
        let mut offset = 0;

        for line in self.text.split('\n') {
            let mut row = String::new();
            let mut row_width = 0;
            for (i, c) in line.char_indices() {
                if offset + i == self.cursor {
                    cursor = (rows.len(), row_width);
                }
                let w = c.width().unwrap_or(0);
                if row_width + w > width {
                    rows.push(std::mem::take(&mut row));
                    row_width = 0;
                    if offset + i == self.cursor {
                        cursor = (rows.len(), 0);
                    }
                }
                row.push(c);
                row_width += w;
            }
            if offset + line.len() == self.cursor {
                if row_width >= width {
                    rows.push(std::mem::take(&mut row));
                    row_width = 0;
                }
                cursor = (rows.len(), row_width);
            }
            rows.push(row);
            offset += line.len() + 1;
        }

        (rows, cursor)
    }
}
