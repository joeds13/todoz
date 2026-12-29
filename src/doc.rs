//! One todo file: its lines, cursor, undo history and copy on disk.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

const UNDO_LIMIT: usize = 500;

/// A line, split so that editing never has to think about the indentation.
/// Joining the two gives back exactly what was in the file. Blank lines are left
/// out, both when reading and when writing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub indent: String,
    pub text: String,
}

impl Line {
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn parse(raw: &str) -> Self {
        let text = raw.trim_start_matches([' ', '\t']);
        Self {
            indent: raw[..raw.len() - text.len()].to_owned(),
            text: text.to_owned(),
        }
    }
}

/// `col` is a byte offset into the line's text, always between graphemes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Sync {
    Unchanged,
    /// Something else edited the file. `lost` if the cursor's line has gone.
    Reloaded {
        lost: bool,
    },
    Deleted,
}

type Snapshot = (Vec<Line>, Pos);

pub struct Doc {
    pub path: PathBuf,
    pub lines: Vec<Line>, // never empty
    pub cur: Pos,
    /// Why the file can't be edited, or couldn't be saved.
    pub error: Option<String>,
    readable: bool,
    disk: Vec<u8>,
    saved: Vec<Line>,
    /// Whether the copy on disk has blank lines.
    blanks: bool,
    crlf: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl Doc {
    pub fn open(path: &Path) -> Self {
        let mut doc = Self {
            path: path.to_owned(),
            lines: vec![Line::default()],
            cur: Pos::default(),
            error: None,
            readable: true,
            disk: Vec::new(),
            saved: vec![Line::default()],
            blanks: false,
            crlf: false,
            undo: Vec::new(),
            redo: Vec::new(),
        };
        doc.sync();
        doc.strip(false);
        doc.saved = doc.lines.clone();
        doc.undo.clear();
        doc.cur = Pos::default();
        doc
    }

    pub fn editable(&self) -> bool {
        self.readable
    }

    /// Whether there are changes that couldn't be saved.
    pub fn dirty(&self) -> bool {
        self.lines != self.saved
    }

    /// How many top-level todos there are.
    pub fn count(&self) -> usize {
        let todo = |l: &&Line| l.indent.is_empty() && !l.text.is_empty();
        self.lines.iter().filter(todo).count()
    }

    // ── Disk ────────────────────────────────────────────────────────────────

    /// Picks up edits made elsewhere, so that saving never overwrites them.
    /// Undo brings back the version from before.
    pub fn sync(&mut self) -> Sync {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Sync::Deleted,
            Err(e) => {
                self.readable = false;
                self.error = Some(format!("Can't read the file: {e}"));
                return Sync::Unchanged;
            }
        };
        if self.readable && bytes == self.disk {
            return Sync::Unchanged;
        }
        let Ok(content) = std::str::from_utf8(&bytes) else {
            self.readable = false;
            self.error = Some("Can't edit the file: it isn't UTF-8 text".into());
            return Sync::Unchanged;
        };
        self.readable = true;
        self.error = None;
        self.crlf = content.contains("\r\n") && !content.replace("\r\n", "").contains('\n');
        let (lines, blanks) = parse(content, self.crlf);
        self.blanks = blanks;
        self.disk = bytes;
        let current = self.lines.iter().filter(|l| !l.is_blank());
        if current.eq(lines.iter().filter(|l| !l.is_blank())) {
            // Only blank lines or line endings changed, and those aren't shown.
            self.saved = self.lines.clone();
            return Sync::Unchanged;
        }
        self.checkpoint();

        // Stay on the same todo, wherever it has moved to. A new one that's
        // still empty isn't in the file, so it stays below the one before it.
        let row = self.cur.row;
        let old = std::mem::replace(&mut self.lines, lines);
        let find = |line: &Line, near: usize| {
            (0..self.lines.len())
                .filter(|&i| self.lines[i] == *line)
                .min_by_key(|i| i.abs_diff(near))
        };
        let moved = if old[row].is_blank() {
            let above = old[..row].iter().rposition(|l| !l.is_blank());
            let below = above.map_or(Some(0), |i| find(&old[i], i).map(|i| i + 1));
            if let Some(below) = below {
                self.lines.insert(below, old[row].clone());
            }
            below
        } else {
            find(&old[row], row)
        };
        self.saved = self.lines.clone();
        self.cur.row = moved.unwrap_or(row);
        self.clamp();
        Sync::Reloaded {
            lost: moved.is_none(),
        }
    }

    /// Writes any changes, replacing the file in one step so that it is never
    /// half written.
    pub fn save(&mut self) {
        if !self.readable || !self.dirty() {
            return;
        }
        match self.write() {
            Ok(()) => {
                self.saved = self.lines.clone();
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Not saved: {e}")),
        }
    }

    /// Gets the file ready to show: up to date and without blank lines.
    pub fn show(&mut self) {
        self.sync();
        self.strip(false);
        self.save();
        if self.readable && self.blanks {
            // If this fails they're still hidden, and nothing of value is lost.
            let _ = self.write();
        }
    }

    fn write(&mut self) -> io::Result<()> {
        let content = self.serialize().into_bytes();
        if content != self.disk {
            write(&self.path, &content)?;
            self.disk = content;
        }
        self.blanks = false;
        Ok(())
    }

    fn serialize(&self) -> String {
        let eol = if self.crlf { "\r\n" } else { "\n" };
        let line = |l: &Line| format!("{}{}{eol}", l.indent, l.text);
        let todos = self.lines.iter().filter(|l| !l.is_blank());
        todos.map(line).collect()
    }

    // ── Undo ────────────────────────────────────────────────────────────────

    /// Call before a change to make it one step to undo.
    pub fn checkpoint(&mut self) {
        if self.undo.last().is_none_or(|(l, _)| *l != self.lines) {
            self.undo.push((self.lines.clone(), self.cur));
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    pub fn undo(&mut self) -> bool {
        // An insert that typed nothing leaves a step that changes nothing.
        while let Some((lines, cur)) = self.undo.pop() {
            if lines != self.lines {
                let now = std::mem::replace(&mut self.lines, lines);
                self.redo.push((now, self.cur));
                self.cur = cur;
                return true;
            }
        }
        false
    }

    pub fn redo(&mut self) -> bool {
        let Some((lines, cur)) = self.redo.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut self.lines, lines);
        self.undo.push((now, self.cur));
        self.cur = cur;
        self.clamp();
        true
    }

    // ── Indentation ─────────────────────────────────────────────────────────

    /// One level of indentation in this file, if it has any.
    fn own_unit(&self) -> Option<String> {
        let indents = || self.lines.iter().map(|l| l.indent.as_str());
        if indents().any(|i| i.starts_with('\t')) {
            return Some("\t".into());
        }
        let spaces = indents().map(str::len).filter(|&n| n > 0).min();
        spaces.map(|n| " ".repeat(n))
    }

    fn unit(&self) -> String {
        self.own_unit().unwrap_or("\t".into())
    }

    /// How deep each line is nested.
    pub fn depths(&self) -> Vec<usize> {
        let unit = self.unit();
        self.lines.iter().map(|l| depth(&l.indent, &unit)).collect()
    }

    pub fn indent(&mut self, row: usize) {
        let unit = self.unit();
        self.lines[row].indent.push_str(&unit);
    }

    pub fn outdent(&mut self, row: usize) {
        let unit = self.unit();
        let indent = &mut self.lines[row].indent;
        if indent.pop() == Some(' ') {
            for _ in 1..unit.len() {
                if indent.ends_with(' ') {
                    indent.pop();
                }
            }
        }
    }

    /// The indentation for a new line below `row`. Below a todo with sub-items
    /// that is a sub-item, so that it doesn't take over the others.
    fn indent_below(&self, row: usize) -> String {
        let depths = self.depths();
        let next_is_child = depths.get(row + 1).is_some_and(|d| *d > depths[row])
            && !self.lines[row].text.is_empty();
        self.lines[row + usize::from(next_is_child)].indent.clone()
    }

    // ── Editing ─────────────────────────────────────────────────────────────

    pub fn text(&self) -> &str {
        &self.lines[self.cur.row].text
    }

    fn text_mut(&mut self) -> &mut String {
        &mut self.lines[self.cur.row].text
    }

    /// Puts the cursor back inside the file after a change.
    pub fn clamp(&mut self) {
        self.cur.row = self.cur.row.min(self.lines.len() - 1);
        self.cur.col = snap(self.text(), self.cur.col);
    }

    /// Removes empty lines, except the cursor's if `keep` is set.
    pub fn strip(&mut self, keep: bool) {
        let row = self.cur.row;
        let gone = |i: usize, l: &Line| l.is_blank() && !(keep && i == row);
        if !self.lines.iter().enumerate().any(|(i, l)| gone(i, l)) {
            return;
        }
        let above = &self.lines[..row];
        let above = above
            .iter()
            .enumerate()
            .filter(|(i, l)| !gone(*i, l))
            .count();
        if gone(row, &self.lines[row]) {
            self.cur = Pos {
                row: above.saturating_sub(1),
                col: 0,
            };
        } else {
            self.cur.row = above;
        }
        let mut i = 0;
        self.lines.retain(|l| {
            i += 1;
            !gone(i - 1, l)
        });
        if self.lines.is_empty() {
            self.lines.push(Line::default());
        }
        self.clamp();
    }

    pub fn insert_char(&mut self, c: char) {
        let col = self.cur.col;
        self.text_mut().insert(col, c);
        self.cur.col += c.len_utf8();
    }

    /// Removes text from the cursor's line, leaving the cursor where it was.
    pub fn cut(&mut self, from: usize, to: usize) -> String {
        self.cur.col = from;
        self.text_mut().drain(from..to).collect()
    }

    pub fn newline(&mut self) {
        let Pos { row, col } = self.cur;
        if self.text().is_empty() && !self.lines[row].indent.is_empty() {
            // Enter on an empty sub-item steps back out of the list.
            self.outdent(row);
            return;
        }
        if self.lines[row].is_blank() {
            return; // already a new line
        }
        let at_end = col == self.text().len();
        let indent = if at_end {
            self.indent_below(row)
        } else {
            self.lines[row].indent.clone()
        };
        let text = self.text_mut().split_off(col);
        self.lines.insert(row + 1, Line { indent, text });
        self.cur = Pos {
            row: row + 1,
            col: 0,
        };
    }

    pub fn open_below(&mut self) {
        let row = self.cur.row;
        let indent = self.indent_below(row);
        self.insert_lines(
            row + 1,
            vec![Line {
                indent,
                ..Line::default()
            }],
        );
    }

    pub fn open_above(&mut self) {
        let row = self.cur.row;
        let indent = self.lines[row].indent.clone();
        self.insert_lines(
            row,
            vec![Line {
                indent,
                ..Line::default()
            }],
        );
    }

    /// Starts a new top-level todo after everything else.
    pub fn open_at_end(&mut self) {
        let end = self.lines.len();
        if self.lines[end - 1].is_blank() {
            self.lines.pop(); // an empty file still has one line
        }
        self.insert_lines(self.lines.len(), vec![Line::default()]);
    }

    pub fn backspace(&mut self) {
        let Pos { row, col } = self.cur;
        if col > 0 {
            self.cut(prev(self.text(), col), col);
        } else if !self.lines[row].indent.is_empty() {
            self.outdent(row);
        } else if row > 0 {
            let line = self.lines.remove(row);
            self.cur.row -= 1;
            self.cur.col = self.text().len();
            self.text_mut().push_str(&line.text);
        }
    }

    pub fn delete(&mut self) {
        let Pos { row, col } = self.cur;
        if col < self.text().len() {
            self.cut(col, next(self.text(), col));
        } else if row + 1 < self.lines.len() {
            let line = self.lines.remove(row + 1);
            self.text_mut().push_str(&line.text);
        }
    }

    pub fn insert_lines(&mut self, row: usize, lines: Vec<Line>) {
        self.lines.splice(row..row, lines);
        self.cur = Pos { row, col: 0 };
    }

    /// The last of the sub-items that belong to any of these lines, or `to`.
    pub fn with_sub_items(&self, from: usize, to: usize) -> usize {
        let depths = self.depths();
        let top = depths[from..=to].iter().min().copied().unwrap_or(0);
        let below = depths[to + 1..].iter().take_while(|&&d| d > top);
        to + below.count()
    }

    /// Where to paste below or above a line without coming between a todo and
    /// its sub-items.
    pub fn put_row(&self, row: usize, after: bool, lines: &[(Line, usize)]) -> usize {
        let depths = self.depths();
        let top = lines.iter().map(|l| l.1).min().unwrap_or(0);
        if after {
            let below = depths[row + 1..].iter().take_while(|&&d| d > top);
            row + 1 + below.count()
        } else {
            row - depths[1..=row]
                .iter()
                .rev()
                .take_while(|&&d| d > top)
                .count()
        }
    }

    /// Lines to paste somewhere else, with how deep each is nested.
    pub fn copy_lines(&self, from: usize, to: usize) -> Vec<(Line, usize)> {
        let lines = self.lines.iter().cloned().zip(self.depths());
        lines.skip(from).take(to + 1 - from).collect()
    }

    /// Inserts copied lines, indented the way this file is.
    pub fn put_lines(&mut self, row: usize, lines: &[(Line, usize)]) {
        let unit = self.own_unit();
        let convert = |(line, nested): &(Line, usize)| {
            let mut line = line.clone();
            if let Some(unit) = &unit {
                let same_kind = line.indent.contains('\t') == (unit == "\t");
                if !same_kind || depth(&line.indent, unit) != *nested {
                    line.indent = unit.repeat(*nested);
                }
            }
            line
        };
        self.insert_lines(row, lines.iter().map(convert).collect());
    }

    pub fn remove_lines(&mut self, from: usize, to: usize) {
        self.lines.drain(from..=to);
        if self.lines.is_empty() {
            self.lines.push(Line::default());
        }
        self.cur = Pos { row: from, col: 0 };
        self.clamp();
    }

    /// Inserts text from the clipboard, which may be several lines.
    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text = text.strip_suffix('\n').unwrap_or(&text);
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        let mut lines: Vec<Line> = clean.split('\n').map(Line::parse).collect();
        let first = lines.remove(0);
        lines.retain(|l| !l.is_blank());

        let Pos { row, col } = self.cur;
        if self.lines[row] == Line::default() {
            self.lines[row].indent = first.indent;
        }
        let rest = self.text_mut().split_off(col);
        self.text_mut().push_str(&first.text);
        self.cur.row += lines.len();
        let below = row + 1;
        self.lines.splice(below..below, lines);
        self.cur.col = self.text().len();
        self.text_mut().push_str(&rest);
        self.clamp(); // the pieces may have joined into one grapheme
    }
}

fn depth(indent: &str, unit: &str) -> usize {
    let spaces = if unit == "\t" { 4 } else { unit.len() };
    let tabs = indent.matches('\t').count();
    tabs + (indent.len() - tabs).div_ceil(spaces)
}

/// The lines that aren't blank, and whether any were.
fn parse(content: &str, crlf: bool) -> (Vec<Line>, bool) {
    if content.is_empty() {
        return (vec![Line::default()], false);
    }
    let content = content.strip_suffix('\n').unwrap_or(content);
    let line = |raw: &str| {
        let ending = if crlf { "\r" } else { "" };
        Line::parse(raw.strip_suffix(ending).unwrap_or(raw))
    };
    let mut lines: Vec<Line> = content.split('\n').map(line).collect();
    let before = lines.len();
    lines.retain(|l| !l.is_blank());
    let blanks = lines.len() < before;
    if lines.is_empty() {
        lines.push(Line::default());
    }
    (lines, blanks)
}

fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    let path = path.canonicalize()?; // replace a symlink's target, not the link
    let permissions = fs::metadata(&path)?.permissions();
    if permissions.readonly() {
        return Err(io::Error::other("the file is read-only"));
    }
    let dir = path.parent().unwrap_or(Path::new("/"));
    let mut temp = tempfile::Builder::new()
        .prefix(".todo.md.")
        .tempfile_in(dir)?;
    temp.write_all(content)?;
    temp.as_file().set_permissions(permissions)?;
    temp.persist(path)?;
    Ok(())
}

// ── Moving through text ─────────────────────────────────────────────────────

/// The nearest grapheme boundary at or before `col`.
pub fn snap(text: &str, col: usize) -> usize {
    let mut col = col.min(text.len());
    while !text.is_char_boundary(col) {
        col -= 1;
    }
    let mut cursor = GraphemeCursor::new(col, text.len(), true);
    if cursor.is_boundary(text, 0).unwrap_or(true) {
        col
    } else {
        prev(text, col)
    }
}

pub fn prev(text: &str, col: usize) -> usize {
    GraphemeCursor::new(col, text.len(), true)
        .prev_boundary(text, 0)
        .ok()
        .flatten()
        .unwrap_or(0)
}

pub fn next(text: &str, col: usize) -> usize {
    GraphemeCursor::new(col, text.len(), true)
        .next_boundary(text, 0)
        .ok()
        .flatten()
        .unwrap_or(text.len())
}

/// Vim's idea of a word: a run of letters or a run of punctuation.
fn class(g: &str) -> u8 {
    match g.chars().next() {
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_ascii_punctuation() && c != '_' => 1,
        _ => 2,
    }
}

/// The byte ranges of the words in `text`.
fn words(text: &str) -> Vec<(usize, usize)> {
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    for (i, g) in text.grapheme_indices(true) {
        let class = class(g);
        if class != 0 {
            match words.last_mut() {
                Some(word) if class == last => word.1 = i + g.len(),
                _ => words.push((i, i + g.len())),
            }
        }
        last = class;
    }
    words
}

pub fn next_word(text: &str, col: usize) -> Option<usize> {
    words(text).iter().map(|w| w.0).find(|&start| start > col)
}

pub fn prev_word(text: &str, col: usize) -> Option<usize> {
    words(text).iter().rev().map(|w| w.0).find(|&s| s < col)
}

/// Where the last character of a word is: this word's, or the next one's if
/// `col` is already there and `or_here` isn't set.
pub fn word_end(text: &str, col: usize, or_here: bool) -> Option<usize> {
    let words = words(text);
    let mut ends = words.iter().map(|w| prev(text, w.1));
    ends.find(|&end| end > col || (or_here && end == col))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(content: &str) -> (tempfile::TempDir, Doc) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".todo.md");
        fs::write(&path, content).unwrap();
        let doc = Doc::open(&path);
        (dir, doc)
    }

    fn saved(doc: &mut Doc) -> String {
        doc.save();
        assert_eq!(doc.error, None);
        fs::read_to_string(&doc.path).unwrap()
    }

    #[test]
    fn unusual_files_round_trip() {
        for content in [
            "a\n",
            "a\n\tb\n  c\n \t d  \n",
            "a\r\n\tb\r\n",
            "mixed\r\nendings\n",
            "- [ ] task\n# heading\n",
            "naïve 👩‍👩‍👧 日本\n",
        ] {
            let (_dir, doc) = doc(content);
            assert_eq!(doc.serialize(), content);
        }
    }

    #[test]
    fn opening_never_writes() {
        let (_dir, mut doc) = doc("no final newline");
        assert_eq!(saved(&mut doc), "no final newline");
        doc.insert_char('x');
        assert_eq!(saved(&mut doc), "xno final newline\n");
    }

    #[test]
    fn indents_the_way_the_file_does() {
        for (content, expected) in [
            ("a\nb\n", "a\n\tb\n"),
            ("a\nb\n  c\n", "a\n  b\n  c\n"),
            ("a\nb\n\tc\n", "a\n\tb\n\tc\n"),
        ] {
            let (_dir, mut doc) = doc(content);
            doc.indent(1);
            assert_eq!(doc.depths()[1], 1);
            assert_eq!(saved(&mut doc), expected);
            doc.outdent(1);
            assert_eq!(saved(&mut doc), content);
        }
    }

    #[test]
    fn enter_and_backspace_follow_the_list() {
        let (_dir, mut doc) = doc("a\n\tb\n");
        doc.cur = Pos { row: 0, col: 1 };
        doc.newline(); // a new first sub-item
        doc.insert_char('x');
        assert_eq!(doc.serialize(), "a\n\tx\n\tb\n");
        doc.cur = Pos { row: 2, col: 1 };
        doc.newline();
        doc.newline(); // empty, so back out
        doc.insert_char('c');
        assert_eq!(doc.serialize(), "a\n\tx\n\tb\nc\n");
        doc.cur = Pos { row: 2, col: 0 };
        doc.backspace();
        assert_eq!(doc.serialize(), "a\n\tx\nb\nc\n");
        doc.backspace();
        assert_eq!(doc.serialize(), "a\n\txb\nc\n");
    }

    #[test]
    fn picks_up_outside_edits_and_follows_the_line() {
        let (_dir, mut doc) = doc("a\nb\n");
        doc.cur.row = 1;
        fs::write(&doc.path, "new\na\nb\n").unwrap();
        assert_eq!(doc.sync(), Sync::Reloaded { lost: false });
        assert_eq!(doc.cur.row, 2);
        fs::write(&doc.path, "a\n").unwrap();
        assert_eq!(doc.sync(), Sync::Reloaded { lost: true });
        assert_eq!(doc.cur.row, 0);
        assert!(doc.undo());
        assert_eq!(saved(&mut doc), "new\na\nb\n");
        fs::remove_file(&doc.path).unwrap();
        assert_eq!(doc.sync(), Sync::Deleted);
    }

    #[test]
    fn blank_lines_go_when_shown_and_are_hidden_after() {
        let (_dir, mut doc) = doc("\na\n\n \t\n\tb\n\n");
        let read = |doc: &Doc| fs::read_to_string(&doc.path).unwrap();
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(read(&doc), "\na\n\n \t\n\tb\n\n", "not shown yet");
        doc.show();
        assert_eq!(read(&doc), "a\n\tb\n");

        // Added elsewhere: hidden, but only written over by the next change.
        fs::write(&doc.path, "a\n\n\tb\n").unwrap();
        assert_eq!(doc.sync(), Sync::Unchanged);
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(saved(&mut doc), "a\n\n\tb\n");
        doc.insert_char('x');
        assert_eq!(saved(&mut doc), "xa\n\tb\n");
    }

    #[test]
    fn a_new_empty_todo_survives_a_reload() {
        let (_dir, mut doc) = doc("a\nb\n");
        doc.open_below();
        assert_eq!(saved(&mut doc), "a\nb\n");
        fs::write(&doc.path, "new\na\n\nb\n").unwrap();
        assert_eq!(doc.sync(), Sync::Reloaded { lost: false });
        assert_eq!(saved(&mut doc), "new\na\n\nb\n");
        doc.insert_char('x');
        assert_eq!(saved(&mut doc), "new\na\nx\nb\n");
    }

    #[test]
    fn undo_and_redo() {
        let (_dir, mut doc) = doc("a\nb\n");
        doc.checkpoint();
        doc.remove_lines(0, 1);
        assert_eq!(doc.serialize(), "");
        assert!(doc.undo());
        assert_eq!(doc.serialize(), "a\nb\n");
        assert!(!doc.undo());
        assert!(doc.redo());
        assert_eq!(doc.serialize(), "");
    }

    #[test]
    fn pastes_lines_in_the_middle() {
        let (_dir, mut doc) = doc("ab\n");
        doc.cur.col = 1;
        doc.paste("1\r\n\t2\r3\x1b\n");
        assert_eq!(doc.serialize(), "a1\n\t2\n3b\n");
        assert_eq!(doc.cur, Pos { row: 2, col: 1 });
    }

    #[test]
    fn leaves_binary_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".todo.md");
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        let mut doc = Doc::open(&path);
        assert!(!doc.editable() && doc.error.is_some());
        doc.insert_char('x');
        doc.save();
        assert_eq!(fs::read(&path).unwrap(), [0xff, 0xfe, 0x00]);
    }

    #[cfg(unix)]
    #[test]
    fn saving_keeps_permissions_and_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (dir, doc) = doc("a\n");
        fs::set_permissions(&doc.path, fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.path().join("link");
        symlink(&doc.path, &link).unwrap();
        let mut linked = Doc::open(&link);
        linked.insert_char('x');
        linked.save();
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&doc.path).unwrap(), "xa\n");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&doc.path), 0o640);

        fs::set_permissions(&doc.path, fs::Permissions::from_mode(0o440)).unwrap();
        linked.insert_char('y');
        linked.save();
        assert!(linked.dirty() && linked.error.is_some());
        assert_eq!(fs::read_to_string(&doc.path).unwrap(), "xa\n");
    }

    #[test]
    fn words_match_vim() {
        let text = "foo, bar_baz  é👍!";
        assert_eq!(next_word(text, 0), Some(3));
        assert_eq!(next_word(text, 3), Some(5));
        assert_eq!(word_end(text, 0, false), Some(2));
        assert_eq!(word_end(text, 2, false), Some(3));
        assert_eq!(word_end(text, 2, true), Some(2));
        assert_eq!(prev_word(text, 5), Some(3));
        assert_eq!(next_word(text, 14), Some(20));
        assert_eq!(next_word(text, 20), None);
    }
}
