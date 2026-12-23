//! 値の読み書き。配列とインライン表は、変えない要素の表記・改行・コメントを残して更新する。

use toml_edit::{Array, Decor, InlineTable, RawString, Value};

use super::layout::join_leads;

/// 値を欄に出す文字列にする。文字列でない要素も、欄から消えないよう表記（`8080`）のまま出す。
pub(super) fn text(value: &Value) -> String {
    match value.as_str() {
        Some(text) => text.into(),
        None => {
            let mut bare = value.clone();
            bare.decor_mut().clear();
            bare.to_string()
        }
    }
}

/// 文字列を、改行を含んでいても 1 行に収まる表記の値にする。
///
/// toml_edit の既定は、改行のある文字列を `"""` で複数行に書く。CRLF の設定では、保存のときに
/// その改行も CRLF になり、入力した値と変わってしまう。
pub(super) fn string(text: &str) -> Value {
    if !text.contains('\n') {
        return text.into();
    }
    // JSON の文字列は、TOML で生のまま書けない DEL を除けば、そのまま TOML の文字列として読める。
    serde_json::to_string(text)
        .ok()
        .and_then(|json| json.replace('\u{7f}', "\\u007f").parse().ok())
        .unwrap_or_else(|| text.into())
}

/// 値だけを差し替え、前後の空白とコメントは残す。
pub(super) fn replace(slot: &mut Value, mut value: Value) {
    *value.decor_mut() = slot.decor().clone();
    *slot = value;
}

/// 配列を `lines` に合わせる。`shown` は、今の要素が欄でどう見えていたかを返す。
pub(super) fn update_array(array: &mut Array, lines: &[String], shown: impl Fn(&str) -> String) {
    let current: Vec<_> = array
        .iter()
        .map(|value| value.as_str().map(&shown))
        .collect();
    let mut kept = unchanged(&current, lines);
    let mut spacing = Spacing::of_array(array);
    let (mut old_end, mut new_end) = (current.len(), lines.len());
    // 変わらない要素で区切った部分ごとに、後ろから直す。前から直すと、残りの要素の番号がずれる。
    loop {
        let anchor = kept.pop();
        let (old_start, new_start) = anchor.map_or((0, 0), |(old, new)| (old + 1, new + 1));
        let (removed, added) = (old_end - old_start, new_end - new_start);
        let replaced = removed.min(added);
        for index in (old_start + replaced..old_end).rev() {
            array.remove(index);
            spacing.remove(index);
        }
        for offset in replaced..added {
            array.insert_formatted(old_start + offset, string(&lines[new_start + offset]));
            spacing.insert(old_start + offset);
        }
        for offset in 0..replaced {
            if let Some(slot) = array.get_mut(old_start + offset) {
                replace(slot, string(&lines[new_start + offset]));
            }
        }
        let Some(anchor) = anchor else { break };
        (old_end, new_end) = anchor;
    }
    spacing.write_array(array);
}

pub(super) fn push_element(array: &mut Array, value: Value) {
    let mut spacing = Spacing::of_array(array);
    spacing.insert(array.len());
    array.push_formatted(value);
    spacing.write_array(array);
}

pub(super) fn remove_element(array: &mut Array, index: usize) {
    if index < array.len() {
        let mut spacing = Spacing::of_array(array);
        spacing.remove(index);
        array.remove(index);
        spacing.write_array(array);
    }
}

/// まだ無いキーを末尾に足す。
pub(super) fn insert_key(table: &mut InlineTable, key: &str, value: Value) {
    let mut spacing = Spacing::of_inline_table(table);
    spacing.insert(table.len());
    table.insert(key, value);
    spacing.write_inline_table(table);
}

pub(super) fn remove_key(table: &mut InlineTable, key: &str) {
    let index = table.iter().position(|(name, _)| name == key);
    if let Some(index) = index {
        let mut spacing = Spacing::of_inline_table(table);
        spacing.remove(index);
        table.remove(key);
        spacing.write_inline_table(table);
    }
}

/// カンマで区切った並びの、要素とカンマを除いた部分（空白・改行・コメント）。
///
/// カンマの後ろから次の要素までは、次の要素の前置きになる。行末のコメントは「次の」要素が持つ
/// ことになるので、要素を消す・挟むときに付け替えないと、隣の要素の説明に変わってしまう。
struct Spacing {
    before: Vec<String>,
    after: Vec<String>,
    /// 最後の要素（末尾にカンマがあれば、その後ろ）から閉じ括弧まで。
    tail: String,
    trailing_comma: bool,
    /// 1 行に書くとき、括弧の内側に入れる空白。
    padding: &'static str,
}

impl Spacing {
    fn of_array(array: &Array) -> Self {
        Self {
            before: array
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    raw(value.decor().prefix(), if index == 0 { "" } else { " " })
                })
                .collect(),
            after: array
                .iter()
                .map(|value| raw(value.decor().suffix(), ""))
                .collect(),
            tail: raw(Some(array.trailing()), ""),
            trailing_comma: array.trailing_comma(),
            padding: "",
        }
    }

    fn write_array(self, array: &mut Array) {
        for (value, (before, after)) in array
            .iter_mut()
            .zip(self.before.into_iter().zip(self.after))
        {
            *value.decor_mut() = Decor::new(before, after);
        }
        array.set_trailing(self.tail);
    }

    fn of_inline_table(table: &InlineTable) -> Self {
        let last = table.len().saturating_sub(1);
        Self {
            before: table
                .iter()
                .map(|(key, _)| {
                    let key = table.key(key);
                    raw(key.and_then(|key| key.leaf_decor().prefix()), " ")
                })
                .collect(),
            after: table
                .iter()
                .enumerate()
                .map(|(index, (_, value))| {
                    raw(value.decor().suffix(), if index == last { " " } else { "" })
                })
                .collect(),
            tail: raw(Some(table.trailing()), ""),
            trailing_comma: table.trailing_comma(),
            padding: " ",
        }
    }

    fn write_inline_table(self, table: &mut InlineTable) {
        for ((mut key, value), (before, after)) in table
            .iter_mut()
            .zip(self.before.into_iter().zip(self.after))
        {
            key.leaf_decor_mut().set_prefix(before);
            value.decor_mut().set_suffix(after);
        }
        table.set_trailing(self.tail);
    }

    /// 要素を抜く。同じ行の後ろにあるコメントは一緒に消し、上の行のコメントは残す。
    fn remove(&mut self, index: usize) {
        let lead = self.before.remove(index);
        let after = self.after.remove(index);
        let last = index == self.before.len();
        let next = if last {
            &mut self.tail
        } else {
            &mut self.before[index]
        };
        let rest = format!("{after}{next}");
        *next = match (rest.split_once('\n'), lead.rfind('\n')) {
            (Some((_, below)), _) => {
                // 1 行目は、前の要素と同じ行に書かれた、前の要素のコメント。
                let (same_line, above) = lead.split_once('\n').unwrap_or_default();
                format!("{same_line}\n{}", join_leads(above, below, false, last))
            }
            // 次の要素が同じ行に続いていれば、消した要素の位置へ詰める。
            (None, _) if !last => lead,
            (None, Some(at)) if lead.contains('#') => format!("{}{rest}", &lead[..=at]),
            (None, _) => rest,
        };
    }

    /// 要素を挟む場所を空ける。1 行に続けるか改行するかは、隣の要素に合わせる。
    fn insert(&mut self, index: usize) {
        let lead = if index < self.before.len() {
            let next = self.before[index].clone();
            match next.split_once('\n') {
                // 前の要素の行末のコメントは前の要素に、次の要素の上のコメントは次の要素に残す。
                Some((same_line, below)) => {
                    self.before[index] = format!("\n{below}");
                    let indent = &below[below.rfind('\n').map_or(0, |at| at + 1)..];
                    format!("{same_line}\n{indent}")
                }
                None => {
                    if index == 0 {
                        self.before[0] = " ".into();
                    }
                    next
                }
            }
        } else {
            let mut rest = std::mem::take(&mut self.tail);
            if !self.trailing_comma
                && let Some(after) = self.after.last_mut()
            {
                rest.insert_str(0, &std::mem::take(after));
            }
            let indent_of = |lead: &String| Some(lead[lead.rfind('\n')? + 1..].to_string());
            if let Some(at) = rest.rfind('\n') {
                // 閉じ括弧だけの行がある。その上に、1 行増やして並べる。
                let closing = rest.split_off(at + 1);
                let indent = self.before.iter().rev().find_map(indent_of);
                rest.push_str(&indent.unwrap_or_else(|| format!("{closing}  ")));
                self.tail = format!("\n{closing}");
                rest
            } else if let Some(last) = self.before.last() {
                self.tail = rest;
                indent_of(last).map_or_else(|| " ".into(), |indent| format!("\n{indent}"))
            } else {
                self.tail = self.padding.into();
                self.padding.into()
            }
        };
        self.before.insert(index, lead);
        self.after.insert(index, String::new());
    }
}

fn raw(text: Option<&RawString>, default: &str) -> String {
    text.and_then(RawString::as_str).unwrap_or(default).into()
}

/// 順序を変えずに両方へ残る要素の組（最長共通部分列）を、前から順に返す。
fn unchanged(old: &[Option<String>], new: &[String]) -> Vec<(usize, usize)> {
    let same = |row: usize, column: usize| old[row].as_deref() == Some(new[column].as_str());
    let shorter = old.len().min(new.len());
    let head = (0..shorter).take_while(|&at| same(at, at)).count();
    let tail = (0..shorter - head)
        .take_while(|&at| same(old.len() - 1 - at, new.len() - 1 - at))
        .count();
    let (rows, columns) = (old.len() - head - tail, new.len() - head - tail);
    let mut pairs: Vec<_> = (0..head).map(|at| (at, at)).collect();
    // 表の大きさは、前後の同じ部分を除いた長さの積。大きな一覧を丸ごと貼り替えたときは、対応を
    // 探しても得るものが無いので、上から順に差し替える。
    if rows.saturating_mul(columns) <= 1_000_000 {
        let width = columns + 1;
        let mut lengths = vec![0_u32; (rows + 1) * width];
        for row in (0..rows).rev() {
            for column in (0..columns).rev() {
                lengths[row * width + column] = if same(head + row, head + column) {
                    lengths[(row + 1) * width + column + 1] + 1
                } else {
                    lengths[(row + 1) * width + column].max(lengths[row * width + column + 1])
                };
            }
        }
        let (mut row, mut column) = (0, 0);
        while row < rows && column < columns {
            if same(head + row, head + column) {
                pairs.push((head + row, head + column));
                row += 1;
                column += 1;
            } else if lengths[(row + 1) * width + column] >= lengths[row * width + column + 1] {
                row += 1;
            } else {
                column += 1;
            }
        }
    }
    pairs.extend(
        (0..tail)
            .rev()
            .map(|at| (old.len() - 1 - at, new.len() - 1 - at)),
    );
    pairs
}
