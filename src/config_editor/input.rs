use ratatui::buffer::CellWidth;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{style::Style, text::Line};

/// UTF-8 のバイト位置で持つカーソル付きの入力欄。移動と削除は常に文字の境界に留まる。
pub(super) struct TextInput {
    pub text: String,
    pub cursor: usize,
}

impl TextInput {
    pub fn new(text: String) -> Self {
        let cursor = text.len();
        Self { text, cursor }
    }

    pub fn insert(&mut self, text: &str) {
        let clean: String = text
            .chars()
            .filter(|ch| !ch.is_control() || *ch == '\n' || *ch == '\t')
            .collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    /// 欄に描く文字列。
    pub fn shown(&self) -> String {
        shown(&self.text)
    }

    /// カーソルの行と桁。描かれる文字列の上で数える。
    pub fn position(&self) -> (usize, usize) {
        let before = shown(&self.text[..self.cursor]);
        (
            before.bytes().filter(|byte| *byte == b'\n').count(),
            cell_widths(last_line(&before)).sum(),
        )
    }

    /// 幅 `width` の欄にカーソルが収まるまで、横へ送る桁数。
    ///
    /// 全角の途中から描こうとすると、ratatui はその文字を丸ごと描く。行全体が 1 桁右へずれて
    /// カーソルと合わなくなるので、文字の境目まで送る。
    pub fn scroll(&self, width: usize) -> usize {
        let before = shown(&self.text[..self.cursor]);
        let (_, column) = self.position();
        let hidden = column.saturating_sub(width.saturating_sub(1));
        cell_widths(last_line(&before)).fold(0, |scrolled, cells| {
            scrolled + if scrolled < hidden { cells } else { 0 }
        })
    }

    pub fn key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('u') if control => {
                let start = self.text[..self.cursor]
                    .rfind('\n')
                    .map_or(0, |index| index + 1);
                self.text.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Char(ch)
                if crate::platform::is_alt_gr_char(&key)
                    || (!control && !key.modifiers.contains(KeyModifiers::ALT)) =>
            {
                self.insert(&ch.to_string())
            }
            KeyCode::Enter => self.insert("\n"),
            KeyCode::Left => self.cursor = self.previous(),
            KeyCode::Right => self.cursor = self.next(),
            KeyCode::Home => {
                self.cursor = self.text[..self.cursor]
                    .rfind('\n')
                    .map_or(0, |index| index + 1)
            }
            KeyCode::End => {
                self.cursor += self.text[self.cursor..]
                    .find('\n')
                    .unwrap_or(self.text.len() - self.cursor)
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let previous = self.previous();
                self.text.drain(previous..self.cursor);
                self.cursor = previous;
            }
            KeyCode::Delete if self.cursor < self.text.len() => {
                self.text.drain(self.cursor..self.next());
            }
            KeyCode::Up => self.vertical(-1),
            KeyCode::Down => self.vertical(1),
            _ => {}
        }
    }

    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }
    fn next(&self) -> usize {
        self.cursor
            + self.text[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8)
    }

    fn vertical(&mut self, delta: isize) {
        let before = &self.text[..self.cursor];
        let row = before.bytes().filter(|byte| *byte == b'\n').count();
        let col = before.rsplit('\n').next().unwrap_or("").chars().count();
        let target = row.saturating_add_signed(delta);
        if target == row {
            return;
        }
        let mut start = 0;
        for (index, line) in self.text.split('\n').enumerate() {
            if index == target {
                self.cursor = start
                    + line
                        .char_indices()
                        .nth(col)
                        .map_or(line.len(), |(byte, _)| byte);
                return;
            }
            start += line.len() + 1;
        }
    }
}

/// タブは空白 1 つで見せ、ほかの制御文字は落とす。ratatui は制御文字をどれも描かないので、タブを
/// そのまま渡すと前後の文字がつながって見える。
fn shown(text: &str) -> String {
    text.chars()
        .map(|ch| if ch == '\t' { ' ' } else { ch })
        .filter(|ch| !ch.is_control() || *ch == '\n')
        .collect()
}

fn last_line(text: &str) -> &str {
    text.rsplit('\n').next().unwrap_or("")
}

/// ratatui が描くときと同じ区切り方・数え方で、1 文字ごとの桁数を返す。
fn cell_widths(line: &str) -> impl Iterator<Item = usize> {
    Line::raw(line)
        .styled_graphemes(Style::default())
        .map(|grapheme| grapheme.symbol.cell_width().into())
        .collect::<Vec<usize>>()
        .into_iter()
}
