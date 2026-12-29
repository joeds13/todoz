//! What's open and how keys and the mouse change it.

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    doc::{self, Doc, Line, Pos, Sync},
    git,
    picker::Picker,
    scan, term, ui,
    width::Widths,
};

const MAX_COUNT: usize = 9999;
const WHEEL: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    /// Whole lines are selected, from this row to the cursor.
    Visual(usize),
    Command(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Editor,
}

enum Register {
    Chars(String),
    /// With how deep each is nested, as the next file may indent differently.
    Lines(Vec<(Line, usize)>),
}

/// Where things were last drawn, to work out what the mouse is over.
#[derive(Default)]
pub struct View {
    pub sidebar: Rect,
    pub sidebar_scroll: usize,
    pub editor: Rect,
    pub scroll: usize,
    pub rows: Vec<ui::Row>,
    /// Keep the cursor in view. Off while scrolling with the wheel.
    pub follow: bool,
}

pub struct App {
    pub root: PathBuf,
    /// The todo file in the home folder, which may not exist.
    global: Option<PathBuf>,
    pub docs: Vec<Doc>,
    pub current: usize,
    pub mode: Mode,
    pub focus: Focus,
    pub message: Option<String>,
    pub warning: Option<String>,
    pub help: bool,
    /// Open while choosing a folder for a new file. It takes all input.
    pub picker: Option<Picker>,
    pub quit: bool,
    pub view: View,
    pub widths: Widths,
    /// Escape sequences to send to the terminal.
    pub escapes: String,
    count: Option<usize>,
    pending: Option<char>,
    register: Register,
    /// The column to aim for when moving up and down, in characters.
    want: usize,
    pointer: &'static str,
    quit_warned: bool,
}

/// The global todo file, if there is one, then those below the root.
fn find(root: &Path, global: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    let mut paths = scan::find(root)?;
    if let Some(global) = global.filter(|path| path.is_file()) {
        paths.retain(|path| path != global);
        paths.insert(0, global.to_owned());
    }
    Ok(paths)
}

impl App {
    pub fn new(root: PathBuf, home: Option<&Path>, cwd: Option<&Path>) -> io::Result<Self> {
        let global = home.map(|home| home.join(scan::FILE_NAME));
        let paths = find(&root, global.as_deref())?;
        let docs: Vec<Doc> = paths.iter().map(|p| Doc::open(p)).collect();
        // Start on the repo todoz was run from, if it has a todo file.
        let current = cwd.and_then(|cwd| {
            (0..docs.len())
                .filter(|&i| Some(&docs[i].path) != global.as_ref())
                .filter(|&i| {
                    docs[i]
                        .path
                        .parent()
                        .is_some_and(|dir| cwd.starts_with(dir))
                })
                .max_by_key(|&i| docs[i].path.components().count())
        });
        let mut app = Self {
            root,
            global,
            docs,
            current: 0,
            mode: Mode::Normal,
            focus: if current.is_some() {
                Focus::Editor
            } else {
                Focus::Sidebar
            },
            message: None,
            warning: git::ignore_warning(),
            help: false,
            picker: None,
            quit: false,
            view: View::default(),
            widths: Widths::default(),
            escapes: String::new(),
            count: None,
            pending: None,
            register: Register::Lines(Vec::new()),
            want: 0,
            pointer: "default",
            quit_warned: false,
        };
        app.select(current.unwrap_or(0));
        Ok(app)
    }

    pub fn doc(&self) -> Option<&Doc> {
        self.docs.get(self.current)
    }

    /// Characters on show that the terminal should be asked the width of.
    pub fn unknown_widths(&self) -> Vec<String> {
        let names: Vec<String> = self.docs.iter().map(|d| self.name(d)).collect();
        let lines = self.doc().into_iter().flat_map(|d| &d.lines);
        let mut found = HashSet::new();
        let picker = self.picker.iter();
        let folders = picker.flat_map(|p| p.folders.iter().map(|f| &f.name).chain([&p.query]));
        for text in names.iter().chain(lines.map(|l| &l.text)).chain(folders) {
            self.widths.unknown(text, &mut found);
        }
        found.into_iter().map(str::to_owned).collect()
    }

    /// The todo file's folder, relative to the root.
    pub fn name(&self, doc: &Doc) -> String {
        if Some(&doc.path) == self.global.as_ref() {
            return "global".into();
        }
        let dir = doc.path.parent().unwrap_or(&doc.path);
        let name = dir.strip_prefix(&self.root).unwrap_or(dir);
        if name.as_os_str().is_empty() {
            return ".".into();
        }
        name.to_string_lossy().into_owned()
    }

    fn select(&mut self, index: usize) {
        self.current = index.min(self.docs.len().saturating_sub(1));
        self.view.scroll = 0;
        self.view.follow = true;
        self.want = 0;
        let mut title = "todoz".to_owned();
        if let Some(doc) = self.docs.get_mut(self.current) {
            doc.show();
        }
        if let Some(doc) = self.doc() {
            title = format!("todoz: {}", self.name(doc));
            let dir = doc.path.parent().unwrap_or(&self.root).to_owned();
            term::working_dir(&mut self.escapes, &dir);
        }
        term::title(&mut self.escapes, &title);
        self.set_mode(Mode::Normal);
    }

    fn set_mode(&mut self, mode: Mode) {
        term::cursor(
            &mut self.escapes,
            matches!(mode, Mode::Insert | Mode::Command(_)),
        );
        self.mode = mode;
        self.count = None;
        self.pending = None;
    }

    // ── Staying up to date ──────────────────────────────────────────────────

    /// Looks for new and deleted todo files.
    pub fn rescan(&mut self) {
        let paths = match find(&self.root, self.global.as_deref()) {
            Ok(paths) => paths,
            Err(e) => {
                self.message = Some(format!("Can't read {}: {e}", self.root.display()));
                return;
            }
        };
        let current = self.doc().map(|d| d.path.clone());
        let mut old = std::mem::take(&mut self.docs);
        for path in &paths {
            let known = old.iter().position(|d| d.path == *path);
            self.docs
                .push(known.map_or_else(|| Doc::open(path), |i| old.swap_remove(i)));
        }
        let position = paths.iter().position(|p| Some(p) == current.as_ref());
        if let Some(index) = position {
            self.current = index;
        } else {
            if let Some(path) = current {
                self.message = Some(format!("{} was deleted", path.display()));
            }
            self.select(self.current);
        }
    }

    /// Picks up edits made elsewhere to files that aren't being edited here,
    /// and tries again to save anything that couldn't be.
    pub fn tick(&mut self) {
        self.sync_current();
        let mut deleted = false;
        for doc in &mut self.docs {
            deleted |= doc.sync() == Sync::Deleted;
            doc.save();
        }
        if deleted {
            self.rescan();
        }
    }

    /// Returns false if the file changed so that a key press meant for the old
    /// version shouldn't be applied to the new one.
    fn sync_current(&mut self) -> bool {
        let Some(doc) = self.docs.get_mut(self.current) else {
            return true;
        };
        match doc.sync() {
            Sync::Unchanged => true,
            Sync::Deleted => {
                self.rescan();
                false
            }
            Sync::Reloaded { lost } => {
                if self.mode != Mode::Insert {
                    doc.strip(false);
                }
                self.message = Some("Reloaded: the file was changed elsewhere".into());
                let safe = !lost && matches!(self.mode, Mode::Normal | Mode::Insert);
                if !safe {
                    self.set_mode(Mode::Normal);
                }
                self.clamp();
                safe
            }
        }
    }

    // ── Events ──────────────────────────────────────────────────────────────

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                self.message = None;
                self.view.follow = true;
                // The picker's keys don't depend on what's in the file.
                if self.picker.is_some() || self.sync_current() {
                    self.key(key);
                }
            }
            Event::Paste(text) => {
                if let Some(picker) = &mut self.picker {
                    picker
                        .query
                        .extend(text.chars().filter(|c| !c.is_control()));
                    picker.search();
                    return;
                }
                self.view.follow = true;
                if self.sync_current() {
                    self.paste(&text);
                }
            }
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::FocusGained => {
                self.rescan();
                self.tick();
                self.warning = git::ignore_warning();
            }
            _ => {}
        }
        if let Some(doc) = self.docs.get_mut(self.current) {
            if self.mode == Mode::Normal {
                doc.strip(true);
            }
            doc.save();
        }
    }

    fn key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.help {
            self.help = false;
            return;
        }
        // Ctrl-[ is Esc, but arrives as itself with the Kitty protocol.
        let code = match key.code {
            KeyCode::Char('[') if ctrl => KeyCode::Esc,
            code => code,
        };
        // Leave Cmd and Alt shortcuts alone rather than typing their letter.
        let shortcut = key
            .modifiers
            .intersects(KeyModifiers::SUPER | KeyModifiers::ALT | KeyModifiers::META);
        if shortcut && matches!(code, KeyCode::Char(_)) {
            return;
        }
        if self.picker.is_some() {
            return self.picker_key(code, ctrl);
        }
        match &mut self.mode {
            Mode::Command(command) => match code {
                KeyCode::Enter => {
                    let command = std::mem::take(command);
                    self.set_mode(Mode::Normal);
                    self.command(command.trim());
                }
                KeyCode::Char('c') if ctrl => self.set_mode(Mode::Normal),
                KeyCode::Char(c) if !ctrl => command.push(c),
                KeyCode::Backspace if command.pop().is_some() => {}
                KeyCode::Esc | KeyCode::Backspace => self.set_mode(Mode::Normal),
                _ => {}
            },
            Mode::Insert => self.insert_key(code, ctrl),
            Mode::Normal | Mode::Visual(_) => match (code, ctrl) {
                (KeyCode::Char('c'), true) if self.mode == Mode::Normal => self.try_quit(),
                (KeyCode::Char('q'), false) if self.pending.is_none() => self.try_quit(),
                (KeyCode::Char('~'), false) => self.open_global(),
                (KeyCode::Char('N'), false) => self.open_picker(),
                (KeyCode::Char('?'), false) => self.help = true,
                (KeyCode::Char(':'), false) => self.set_mode(Mode::Command(String::new())),
                (KeyCode::Tab, _) => self.set_focus(match self.focus {
                    Focus::Sidebar => Focus::Editor,
                    Focus::Editor => Focus::Sidebar,
                }),
                (KeyCode::Char('h'), true) => self.set_focus(Focus::Sidebar),
                (KeyCode::Char('l'), true) => self.set_focus(Focus::Editor),
                _ if self.focus == Focus::Sidebar => self.sidebar_key(code),
                _ => self.normal_key(code, ctrl),
            },
        }
    }

    fn open_global(&mut self) {
        // It may have been created since the last look.
        self.rescan();
        let is_global = |d: &Doc| Some(&d.path) == self.global.as_ref();
        if let Some(index) = self.docs.iter().position(is_global) {
            self.select(index);
            self.set_focus(Focus::Editor);
        } else {
            self.message = Some("There's no ~/.todo.md. Create it to have a global list".into());
        }
    }

    // ── Creating a file ─────────────────────────────────────────────────────

    fn open_picker(&mut self) {
        self.set_mode(Mode::Normal);
        match scan::folders(&self.root) {
            Ok(folders) => {
                self.picker = Some(Picker::new(&self.root, folders));
                term::cursor(&mut self.escapes, true);
            }
            Err(e) => self.message = Some(format!("Can't read {}: {e}", self.root.display())),
        }
    }

    fn close_picker(&mut self) {
        self.picker = None;
        self.set_mode(Mode::Normal);
    }

    fn picker_key(&mut self, code: KeyCode, ctrl: bool) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let query = &mut picker.query;
        match code {
            KeyCode::Enter => return self.create_chosen(),
            KeyCode::Esc => return self.close_picker(),
            KeyCode::Char('c') if ctrl => return self.close_picker(),
            KeyCode::Down => return picker.select(picker.selected + 1),
            KeyCode::Up => return picker.select(picker.selected.saturating_sub(1)),
            KeyCode::Char('n' | 'j') if ctrl => return picker.select(picker.selected + 1),
            KeyCode::Char('p' | 'k') if ctrl => {
                return picker.select(picker.selected.saturating_sub(1));
            }
            KeyCode::Char('u') if ctrl => query.clear(),
            KeyCode::Char('w') if ctrl => {
                query.truncate(doc::prev_word(query, query.len()).unwrap_or(0));
            }
            KeyCode::Char(c) if !ctrl => query.push(c),
            KeyCode::Backspace => query.truncate(doc::prev(query, query.len())),
            _ => return,
        }
        picker.search();
    }

    fn picker_mouse(&mut self, kind: MouseEventKind, at: Position) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let hit = picker.hit(at);
        match (kind, hit) {
            (MouseEventKind::Moved, _) => {
                self.set_pointer(if hit.is_some() { "pointer" } else { "default" });
            }
            (MouseEventKind::Down(MouseButton::Left), Some(index)) => {
                picker.select(index);
                self.create_chosen();
            }
            (MouseEventKind::Down(_), _) if !picker.area.contains(at) => self.close_picker(),
            (MouseEventKind::ScrollDown, _) => picker.select(picker.selected + 1),
            (MouseEventKind::ScrollUp, _) => picker.select(picker.selected.saturating_sub(1)),
            _ => {}
        }
    }

    /// Creates an empty file in the picker's chosen folder, ready to type in.
    fn create_chosen(&mut self) {
        let Some(folder) = self.picker.as_ref().and_then(Picker::chosen) else {
            return;
        };
        let path = folder.path.join(scan::FILE_NAME);
        self.close_picker();
        // This never replaces a file. If one has just appeared, open that.
        if let Err(e) = fs::File::create_new(&path)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            self.message = Some(format!("Can't create {}: {e}", path.display()));
            return;
        }
        self.rescan();
        let Some(index) = self.docs.iter().position(|d| d.path == path) else {
            self.message = Some(format!("Can't open {}", path.display()));
            return;
        };
        self.select(index);
        self.set_focus(Focus::Editor);
        if self.docs[index].lines.iter().all(Line::is_blank) {
            self.start_insert(KeyCode::Char('i'));
        }
    }

    fn set_focus(&mut self, focus: Focus) {
        self.focus = focus;
        self.set_mode(Mode::Normal);
    }

    fn command(&mut self, command: &str) {
        match command {
            "q" | "wq" | "x" | "qa" | "wqa" => self.try_quit(),
            "q!" | "qa!" => self.quit = true,
            "w" | "" => {} // always saved
            _ => self.message = Some(format!("Unknown command: {command}")),
        }
    }

    fn try_quit(&mut self) {
        for doc in &mut self.docs {
            doc.save();
        }
        let unsaved = self.docs.iter().find(|d| d.dirty());
        if let (Some(doc), false) = (unsaved, self.quit_warned) {
            let name = self.name(doc);
            self.message = Some(format!(
                "{name} isn't saved. Quit again to lose the changes"
            ));
            self.quit_warned = true;
        } else {
            self.quit = true;
        }
    }

    fn sidebar_key(&mut self, code: KeyCode) {
        let last = self.docs.len().saturating_sub(1);
        match code {
            KeyCode::Char('j') | KeyCode::Down => self.select(self.current + 1),
            KeyCode::Char('k') | KeyCode::Up => self.select(self.current.saturating_sub(1)),
            KeyCode::Char('g') | KeyCode::Home => self.select(0),
            KeyCode::Char('G') | KeyCode::End => self.select(last),
            KeyCode::Char('p' | 'P') => self.put_at_end(),
            KeyCode::Char('o') => self.new_at_end(),
            KeyCode::Enter | KeyCode::Char('l' | 'i') | KeyCode::Right => {
                self.set_focus(Focus::Editor);
            }
            _ => {}
        }
    }

    fn insert_key(&mut self, code: KeyCode, ctrl: bool) {
        let Some(doc) = self.docs.get_mut(self.current) else {
            return;
        };
        let Pos { row, col } = doc.cur;
        match code {
            KeyCode::Esc => return self.end_insert(),
            KeyCode::Char('c') if ctrl => return self.end_insert(),
            KeyCode::Char('w') if ctrl => {
                doc.cut(doc::prev_word(doc.text(), col).unwrap_or(0), col);
            }
            KeyCode::Char('u') if ctrl => {
                doc.cut(0, col);
            }
            KeyCode::Char(c) if !ctrl => doc.insert_char(c),
            KeyCode::Enter => doc.newline(),
            KeyCode::Backspace => doc.backspace(),
            KeyCode::Delete => doc.delete(),
            KeyCode::Tab => doc.indent(row),
            KeyCode::BackTab => doc.outdent(row),
            KeyCode::Left => doc.cur.col = doc::prev(doc.text(), col),
            KeyCode::Right => doc.cur.col = doc::next(doc.text(), col),
            KeyCode::Home => doc.cur.col = 0,
            KeyCode::End => doc.cur.col = doc.text().len(),
            KeyCode::Up => return self.vertical(row.saturating_sub(1)),
            KeyCode::Down => return self.vertical(row + 1),
            _ => return,
        }
        self.remember_column();
    }

    fn end_insert(&mut self) {
        self.set_mode(Mode::Normal);
        if let Some(doc) = self.docs.get_mut(self.current) {
            doc.strip(false);
            doc.cur.col = doc::prev(doc.text(), doc.cur.col);
        }
        self.remember_column();
    }

    fn normal_key(&mut self, code: KeyCode, ctrl: bool) {
        if self.docs.is_empty() {
            return;
        }
        if let KeyCode::Char(c @ '0'..='9') = code
            && (c != '0' || self.count.is_some())
        {
            let digit = c as usize - '0' as usize;
            self.count = Some((self.count.unwrap_or(0) * 10 + digit).min(MAX_COUNT));
            return;
        }
        let pending = self.pending.take();
        // An operator keeps its count for the motion: 3dd and d3d are the same.
        if let (None, KeyCode::Char(c @ ('d' | 'c' | 'y' | '>' | '<' | 'g')), false) =
            (pending, code, ctrl)
            && (c == 'g' || self.mode == Mode::Normal)
        {
            self.pending = Some(c);
            return;
        }
        let count = self.count.take();
        let n = count.unwrap_or(1);
        let Some(doc) = self.docs.get(self.current) else {
            return;
        };
        let row = doc.cur.row;
        let last = doc.lines.len() - 1;

        if let Some(op) = pending {
            match (op, code) {
                ('g', KeyCode::Char('g')) => self.vertical(count.map_or(0, |n| n - 1)),
                ('g', _) => {}
                (_, KeyCode::Char(c)) if c == op => self.lines_op(op, row, (row + n - 1).min(last)),
                (_, KeyCode::Char('j') | KeyCode::Down) if row < last => {
                    self.lines_op(op, row, (row + n).min(last));
                }
                (_, KeyCode::Char('k') | KeyCode::Up) if row > 0 => {
                    self.lines_op(op, row.saturating_sub(n), row);
                }
                (_, KeyCode::Char('G')) => self.lines_op(op, row, last),
                ('d' | 'c' | 'y', _) => self.motion_op(op, code, n),
                _ => {}
            }
            return;
        }
        if let Mode::Visual(anchor) = self.mode {
            let anchor = anchor.min(last);
            let (from, to) = (row.min(anchor), row.max(anchor));
            match code {
                KeyCode::Esc | KeyCode::Char('V' | 'v') => return self.set_mode(Mode::Normal),
                KeyCode::Char('c') if ctrl => return self.set_mode(Mode::Normal),
                _ if ctrl => {}
                KeyCode::Char('x') => return self.lines_op('d', from, to),
                KeyCode::Char(op @ ('d' | 'c' | 'y' | '>' | '<')) => {
                    return self.lines_op(op, from, to);
                }
                KeyCode::Char('j' | 'k' | 'G') | KeyCode::Down | KeyCode::Up => {}
                _ => return,
            }
        }
        match code {
            KeyCode::Char('r') if ctrl => self.history(Doc::redo),
            KeyCode::Char('d') if ctrl => self.vertical(row + self.half_page()),
            KeyCode::Char('u') if ctrl => self.vertical(row.saturating_sub(self.half_page())),
            _ if ctrl => {}
            KeyCode::Char('j') | KeyCode::Down => self.vertical(row + n),
            KeyCode::Char('k') | KeyCode::Up => self.vertical(row.saturating_sub(n)),
            KeyCode::Char('G') => self.vertical(count.map_or(last, |n| n - 1)),
            KeyCode::PageDown => self.vertical(row + self.half_page() * 2),
            KeyCode::PageUp => self.vertical(row.saturating_sub(self.half_page() * 2)),
            KeyCode::Char('u') => self.history(Doc::undo),
            KeyCode::Char('V' | 'v') => self.set_mode(Mode::Visual(row)),
            KeyCode::Char('i' | 'a' | 'I' | 'A' | 'o' | 'O') => self.start_insert(code),
            KeyCode::Char('x') | KeyCode::Delete => self.motion_op('d', KeyCode::Char('l'), n),
            KeyCode::Char('D') => self.motion_op('d', KeyCode::Char('$'), 1),
            KeyCode::Char('C') => self.motion_op('c', KeyCode::Char('$'), 1),
            KeyCode::Char('p') => self.put(true, n),
            KeyCode::Char('P') => self.put(false, n),
            _ => self.motion(code, n),
        }
    }

    // ── Moving ──────────────────────────────────────────────────────────────

    fn half_page(&self) -> usize {
        (usize::from(self.view.editor.height) / 2).max(1)
    }

    /// Moves to a row, keeping to the same column where the line is long enough.
    fn vertical(&mut self, row: usize) {
        let Some(doc) = self.docs.get_mut(self.current) else {
            return;
        };
        doc.cur.row = row.min(doc.lines.len() - 1);
        let column = doc.text().grapheme_indices(true).nth(self.want);
        doc.cur.col = column.map_or(doc.text().len(), |(i, _)| i);
        self.clamp();
    }

    /// Outside insert mode the cursor is on a character, not after the last one.
    fn clamp(&mut self) {
        if let Some(doc) = self.docs.get_mut(self.current) {
            doc.clamp();
            if self.mode != Mode::Insert && doc.cur.col == doc.text().len() {
                doc.cur.col = doc::prev(doc.text(), doc.cur.col);
            }
        }
    }

    fn remember_column(&mut self) {
        if let Some(doc) = self.doc() {
            self.want = doc.text()[..doc.cur.col].graphemes(true).count();
        }
    }

    fn motion(&mut self, code: KeyCode, n: usize) {
        let Some(doc) = self.docs.get_mut(self.current) else {
            return;
        };
        for _ in 0..n {
            let Pos { row, col } = doc.cur;
            let text = doc.text();
            let below = (row + 1 < doc.lines.len()).then_some(row + 1);
            let start = |row| Pos { row, col: 0 };
            doc.cur = match code {
                KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => Pos {
                    row,
                    col: doc::prev(text, col),
                },
                KeyCode::Char('l' | ' ') | KeyCode::Right => Pos {
                    row,
                    col: doc::next(text, col),
                },
                KeyCode::Char('0' | '^') | KeyCode::Home => start(row),
                KeyCode::Char('$') | KeyCode::End => Pos {
                    row,
                    col: text.len(),
                },
                KeyCode::Enter => below.map_or(doc.cur, start),
                KeyCode::Char('w') => match (doc::next_word(text, col), below) {
                    (Some(col), _) => Pos { row, col },
                    (None, Some(below)) => start(below),
                    (None, None) => Pos {
                        row,
                        col: text.len(),
                    },
                },
                KeyCode::Char('e') => match (doc::word_end(text, col, false), below) {
                    (Some(col), _) => Pos { row, col },
                    (None, Some(below)) => {
                        let end = doc::word_end(&doc.lines[below].text, 0, true);
                        Pos {
                            row: below,
                            col: end.unwrap_or(0),
                        }
                    }
                    (None, None) => doc.cur,
                },
                KeyCode::Char('b') => match doc::prev_word(text, col) {
                    Some(col) => Pos { row, col },
                    None if row > 0 => {
                        let above = &doc.lines[row - 1].text;
                        Pos {
                            row: row - 1,
                            col: doc::prev_word(above, above.len()).unwrap_or(0),
                        }
                    }
                    None => start(row),
                },
                _ => return,
            };
        }
        self.clamp();
        self.remember_column();
        if matches!(code, KeyCode::Char('$') | KeyCode::End) {
            self.want = usize::MAX; // stick to the end of every line
        }
    }

    // ── Changing ────────────────────────────────────────────────────────────

    /// The current file, ready for one undoable change.
    fn edit(&mut self) -> Option<&mut Doc> {
        let doc = self.docs.get_mut(self.current)?;
        if !doc.editable() {
            return None; // the status line says why
        }
        doc.checkpoint();
        Some(doc)
    }

    fn history(&mut self, step: fn(&mut Doc) -> bool) {
        self.set_mode(Mode::Normal);
        let doc = &mut self.docs[self.current];
        if !doc.editable() || !step(doc) {
            self.message = Some("Nothing more to undo or redo".into());
        }
        self.clamp();
        self.remember_column();
    }

    fn start_insert(&mut self, code: KeyCode) {
        let Some(doc) = self.edit() else { return };
        match code {
            KeyCode::Char('a') => doc.cur.col = doc::next(doc.text(), doc.cur.col),
            KeyCode::Char('I') => doc.cur.col = 0,
            KeyCode::Char('A') => doc.cur.col = doc.text().len(),
            KeyCode::Char('o') => doc.open_below(),
            KeyCode::Char('O') => doc.open_above(),
            _ => {}
        }
        self.set_mode(Mode::Insert);
        self.remember_column();
    }

    /// From the list: starts a new todo at the end of the chosen file.
    fn new_at_end(&mut self) {
        let Some(doc) = self.edit() else { return };
        doc.open_at_end();
        self.set_focus(Focus::Editor);
        self.set_mode(Mode::Insert);
        self.remember_column();
    }

    fn yank(&mut self, register: Register) {
        let text = match &register {
            Register::Chars(text) => text.clone(),
            Register::Lines(lines) => lines
                .iter()
                .map(|(l, _)| format!("{}{}\n", l.indent, l.text))
                .collect(),
        };
        term::copy(&mut self.escapes, &text);
        self.register = register;
    }

    /// Applies an operator to whole lines. Cutting and copying include their
    /// sub-items.
    fn lines_op(&mut self, op: char, from: usize, to: usize) {
        self.set_mode(Mode::Normal);
        let to = match op {
            'd' | 'y' => self.docs[self.current].with_sub_items(from, to),
            _ => to,
        };
        if op == 'y' {
            let doc = &mut self.docs[self.current];
            doc.cur.row = from;
            let lines = doc.copy_lines(from, to);
            if lines.len() > 1 {
                self.message = Some(format!("{} lines copied", lines.len()));
            }
            self.yank(Register::Lines(lines));
            return self.clamp();
        }
        let Some(doc) = self.edit() else { return };
        match op {
            'd' => {
                let cut = doc.copy_lines(from, to);
                doc.remove_lines(from, to);
                self.register = Register::Lines(cut);
            }
            'c' => {
                let removed = doc.copy_lines(from, to);
                doc.lines.drain(from + 1..=to);
                doc.lines[from].text.clear();
                doc.cur = Pos { row: from, col: 0 };
                self.register = Register::Lines(removed);
                self.set_mode(Mode::Insert);
            }
            _ => {
                for row in from..=to {
                    if op == '<' {
                        doc.outdent(row);
                    } else if !doc.lines[row].text.is_empty() {
                        doc.indent(row);
                    }
                }
                doc.cur.row = from;
            }
        }
        self.clamp();
        self.remember_column();
    }

    /// Applies an operator from the cursor to where a motion ends on the line.
    fn motion_op(&mut self, op: char, code: KeyCode, n: usize) {
        let doc = &self.docs[self.current];
        let (text, col) = (doc.text(), doc.cur.col);
        let on_space = text[col..].starts_with(char::is_whitespace);
        let mut to = col;
        for _ in 0..n {
            to = match code {
                KeyCode::Char('h') | KeyCode::Left => doc::prev(text, to),
                KeyCode::Char('l') | KeyCode::Right => doc::next(text, to),
                KeyCode::Char('0' | '^') | KeyCode::Home => 0,
                KeyCode::Char('$') | KeyCode::End => text.len(),
                // As in Vim, cw leaves the space after the word.
                KeyCode::Char('w') if op == 'c' && !on_space => {
                    doc::next(text, doc::word_end(text, to, true).unwrap_or(text.len()))
                }
                KeyCode::Char('w') => doc::next_word(text, to).unwrap_or(text.len()),
                KeyCode::Char('e') => doc::next(
                    text,
                    doc::word_end(text, to, to != col).unwrap_or(text.len()),
                ),
                KeyCode::Char('b') => doc::prev_word(text, to).unwrap_or(0),
                _ => return,
            };
        }
        let (from, to) = (col.min(to), col.max(to));
        if op == 'y' {
            let text = text[from..to].to_owned();
            self.docs[self.current].cur.col = from;
            self.yank(Register::Chars(text));
        } else {
            let Some(doc) = self.edit() else { return };
            let cut = doc.cut(from, to);
            if !cut.is_empty() {
                self.register = Register::Chars(cut);
            }
            if op == 'c' {
                self.set_mode(Mode::Insert);
            }
        }
        self.clamp();
        self.remember_column();
    }

    fn put(&mut self, after: bool, n: usize) {
        let Some(doc) = self.docs.get_mut(self.current).filter(|d| d.editable()) else {
            return;
        };
        doc.checkpoint();
        match &self.register {
            Register::Lines(lines) if lines.is_empty() => {}
            Register::Lines(lines) => {
                let row = doc.put_row(doc.cur.row, after, lines);
                doc.put_lines(row, &vec![lines.as_slice(); n].concat());
            }
            Register::Chars(text) => {
                if after {
                    doc.cur.col = doc::next(doc.text(), doc.cur.col);
                }
                doc.paste(&text.repeat(n));
                doc.cur.col = doc::prev(doc.text(), doc.cur.col);
            }
        }
        self.clamp();
        self.remember_column();
    }

    pub fn can_put(&self) -> bool {
        !matches!(&self.register, Register::Lines(lines) if lines.is_empty())
    }

    /// Pastes from the list: adds to the end of the chosen file.
    fn put_at_end(&mut self) {
        if !self.can_put() {
            return;
        }
        let Some(doc) = self.docs.get_mut(self.current).filter(|d| d.editable()) else {
            return;
        };
        doc.checkpoint();
        let end = doc.lines.len();
        match &self.register {
            Register::Lines(lines) => doc.put_lines(end, lines),
            Register::Chars(text) => doc.insert_lines(end, vec![Line::parse(text)]),
        }
        let name = self.name(&self.docs[self.current]);
        self.message = Some(format!("Pasted at the end of {name}"));
        self.remember_column();
    }

    fn paste(&mut self, text: &str) {
        match &mut self.mode {
            Mode::Command(command) => {
                command.extend(text.chars().filter(|c| !c.is_control()));
                return;
            }
            Mode::Insert => {
                if let Some(doc) = self.docs.get_mut(self.current) {
                    doc.paste(text);
                }
            }
            _ => {
                self.set_focus(Focus::Editor);
                if let Some(doc) = self.edit() {
                    doc.paste(text);
                }
            }
        }
        self.clamp();
        self.remember_column();
    }

    // ── Mouse ───────────────────────────────────────────────────────────────

    fn set_pointer(&mut self, shape: &'static str) {
        if shape != self.pointer {
            self.pointer = shape;
            term::pointer(&mut self.escapes, shape);
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        let at = Position::new(mouse.column, mouse.row);
        if self.picker.is_some() {
            return self.picker_mouse(mouse.kind, at);
        }
        let sidebar = self.view.sidebar.contains(at);
        let editor = self.view.editor.contains(at);
        match mouse.kind {
            MouseEventKind::Moved => {
                let hit = self.sidebar_hit(at).is_some();
                self.set_pointer(match (hit, editor) {
                    (true, _) => "pointer",
                    (_, true) => "text",
                    _ => "default",
                });
            }
            MouseEventKind::Down(_) if self.help => self.help = false,
            MouseEventKind::Down(MouseButton::Left) => {
                // What was clicked may have moved if the file was reloaded.
                if !self.sync_current() {
                    return;
                }
                if let Some(index) = self.sidebar_hit(at) {
                    self.finish_insert();
                    self.select(index);
                    self.set_focus(Focus::Sidebar);
                } else if editor && let Some(pos) = self.editor_hit(at) {
                    self.focus = Focus::Editor;
                    if self.mode != Mode::Insert {
                        self.set_mode(Mode::Normal);
                    }
                    self.docs[self.current].cur = pos;
                    self.clamp();
                    self.remember_column();
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.focus == Focus::Editor && editor => {
                let Some(pos) = self.editor_hit(at) else {
                    return;
                };
                let row = self.docs[self.current].cur.row;
                if self.mode == Mode::Normal && pos.row != row {
                    self.set_mode(Mode::Visual(row));
                }
                if matches!(self.mode, Mode::Visual(_)) {
                    self.vertical(pos.row);
                }
            }
            MouseEventKind::ScrollDown if sidebar => self.view.sidebar_scroll += 1,
            MouseEventKind::ScrollUp if sidebar => {
                self.view.sidebar_scroll = self.view.sidebar_scroll.saturating_sub(1);
            }
            // Drawing stops these at the end.
            MouseEventKind::ScrollDown => {
                self.view.follow = false;
                self.view.scroll += WHEEL;
            }
            MouseEventKind::ScrollUp => {
                self.view.follow = false;
                self.view.scroll = self.view.scroll.saturating_sub(WHEEL);
            }
            _ => {}
        }
    }

    /// Leaves insert mode properly before going to another file.
    fn finish_insert(&mut self) {
        if self.mode == Mode::Insert {
            self.end_insert();
            self.docs[self.current].save();
        }
    }

    fn sidebar_hit(&self, at: Position) -> Option<usize> {
        let area = self.view.sidebar;
        let index = usize::from(at.y.checked_sub(area.y)?) + self.view.sidebar_scroll;
        (area.contains(at) && index < self.docs.len()).then_some(index)
    }

    fn editor_hit(&self, at: Position) -> Option<Pos> {
        let area = self.view.editor;
        let doc = self.doc()?;
        let index = usize::from(at.y - area.y) + self.view.scroll;
        let Some(row) = self.view.rows.get(index) else {
            // Below the last line.
            let row = doc.lines.len() - 1;
            let col = doc.lines[row].text.len();
            return Some(Pos { row, col });
        };
        // The rows may be from before the last change.
        let text = doc.lines.get(row.line)?.text.get(row.start..row.end)?;
        let x = usize::from(at.x - area.x).saturating_sub(row.x);
        let mut col = self.widths.column_at(text, x);
        if col == text.len() && row.wraps {
            col = doc::prev(text, col); // the end belongs to the next row
        }
        Some(Pos {
            row: row.line,
            col: row.start + col,
        })
    }
}
