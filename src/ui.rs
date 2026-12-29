//! Draws the app. Colours come from the terminal's own theme.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Position, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    app::{App, Focus, Mode},
    doc::Doc,
    picker::Picker,
    width::{Widths, mend},
};

pub const VERSION: &str = if env!("CARGO_PKG_VERSION_PRE").is_empty() {
    // annover's 2026.4 is 2026.4.0 in Cargo.toml.
    concat!(
        env!("CARGO_PKG_VERSION_MAJOR"),
        ".",
        env!("CARGO_PKG_VERSION_MINOR")
    )
} else {
    concat!(
        env!("CARGO_PKG_VERSION_MAJOR"),
        ".",
        env!("CARGO_PKG_VERSION_MINOR"),
        "-",
        env!("CARGO_PKG_VERSION_PRE")
    )
};

const MAX_DEPTH: usize = 6;

/// Empty rows to leave below the last todo.
const PADDING: usize = 2;

/// The size of the folder picker, if there's room.
const PICKER: (u16, u16) = (64, 18);

const HELP: &str = "\
Tab  Ctrl-h/l     switch between the list and the todos
~                 open the global list, ~/.todo.md
N                 new .todo.md in a folder you choose
h j k l  w b e    move
0 $  gg G         start/end of the line, first/last line
i a I A           type here
o O               new todo below/above (o in the list: at the end)
Tab  Shift-Tab    indent/outdent (while typing)
>> <<             indent/outdent
dd yy             cut, copy a todo and its sub-items
cc                change a line
p P               paste below/above, in any file
d y c + motion    the same for part of a line
x D C             delete a character, delete/change to the end
V                 select lines (or drag the mouse)
u  Ctrl-r         undo, redo
q  :q             quit

Every change is saved straight away.";

/// One row on screen: a line of the file, or part of one that wraps.
#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// Where the text starts, after the bullet.
    pub x: usize,
    /// Whether the line carries on below.
    pub wraps: bool,
}

fn layout(doc: &Doc, widths: &Widths, columns: usize) -> Vec<Row> {
    let depths = doc.depths();
    let mut rows = Vec::new();
    for (line, (content, depth)) in doc.lines.iter().zip(depths).enumerate() {
        let x = 2 + 2 * depth.min(MAX_DEPTH);
        // Leave a column for the cursor after the last character.
        let parts = widths.wrap(&content.text, columns.saturating_sub(x + 1).max(1));
        let last = parts.len() - 1;
        rows.extend(parts.into_iter().enumerate().map(|(i, (start, end))| Row {
            line,
            start,
            end,
            x,
            wraps: i < last,
        }));
    }
    rows
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [main, status] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(frame.area());
    let longest = app.docs.iter().map(|d| app.widths.text(&app.name(d))).max();
    let sidebar_width = (longest.unwrap_or(0) as u16).saturating_add(9).max(18);
    let [sidebar, editor] = Layout::horizontal([
        Constraint::Length(sidebar_width.min(main.width / 3)),
        Constraint::Min(0),
    ])
    .areas(main);

    draw_sidebar(frame, app, sidebar);
    draw_editor(frame, app, editor);
    draw_status(frame, app, status);
    if app.help {
        draw_help(frame);
    }
    if let Some(picker) = &mut app.picker {
        draw_picker(frame, picker, &app.widths);
    }
}

fn draw_sidebar(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Sidebar;
    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(Style::new().dark_gray())
        .title(Line::from(" todoz ").bold());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // A gap below the title, as in the editor.
    let inner = Rect {
        y: inner.y + 1,
        height: inner.height.saturating_sub(1),
        ..inner
    };

    let height = usize::from(inner.height);
    let mut scroll = app.view.sidebar_scroll;
    if app.view.follow {
        scroll = scroll_to(scroll, app.current, height);
    }
    scroll = scroll.min(app.docs.len().saturating_sub(height));
    app.view.sidebar_scroll = scroll;
    app.view.sidebar = inner;

    let columns = usize::from(inner.width);
    let visible = app.docs.iter().enumerate().skip(scroll).take(height);
    for ((i, doc), y) in visible.zip(inner.y..) {
        let count = if doc.error.is_some() {
            "!".to_owned()
        } else {
            doc.count().to_string()
        };
        let row = Rect {
            y,
            height: 1,
            ..inner
        };
        let name = app
            .widths
            .fit(&app.name(doc), columns.saturating_sub(count.len() + 3));
        let count = Line::from(vec![Span::raw(count).dim(), Span::raw(" ")]);
        frame.render_widget(count.right_aligned(), row);
        let buffer = frame.buffer_mut();
        app.widths
            .draw(buffer, row, &format!(" {name}"), Style::new());
        match (i == app.current, focused) {
            (true, true) => buffer.set_style(row, Style::new().blue().bold().reversed()),
            (true, false) => buffer.set_style(row, Style::new().blue().bold()),
            _ => {}
        }
    }
}

/// The least scrolling that shows a row.
fn scroll_to(scroll: usize, row: usize, height: usize) -> usize {
    scroll.max((row + 1).saturating_sub(height)).min(row)
}

fn draw_editor(frame: &mut Frame, app: &mut App, area: Rect) {
    let mut area = area.inner(Margin::new(1, 0));
    if let Some(warning) = &app.warning {
        let text = Paragraph::new(format!("⚠ {warning}"))
            .yellow()
            .wrap(Wrap { trim: true });
        // Up to three rows, then a gap.
        let rows = (warning.width() + 2).div_ceil(usize::from(area.width.max(1)));
        let height = (rows as u16 + 1).min(3);
        let [top, rest] =
            Layout::vertical([Constraint::Length(height + 1), Constraint::Min(0)]).areas(area);
        frame.render_widget(text, Rect { height, ..top }.intersection(top));
        area = rest;
    }
    let Some(doc) = app.docs.get(app.current) else {
        app.view.editor = Rect::default();
        app.view.rows.clear();
        let text = format!(
            "No .todo.md files in {}\n\nPress N to create one.",
            app.root.display()
        );
        frame.render_widget(Paragraph::new(text).dim().wrap(Wrap { trim: true }), area);
        return;
    };
    let title = Style::new().bold();
    app.widths
        .draw(frame.buffer_mut(), area, &app.name(doc), title);
    let area = Rect {
        y: area.y + 2.min(area.height),
        height: area.height.saturating_sub(2),
        ..area
    };

    let rows = layout(doc, &app.widths, area.width.into());
    let height = usize::from(area.height);
    let cur = doc.cur;
    let cursor_row = rows
        .iter()
        .position(|r| r.line == cur.row && (cur.col < r.end || !r.wraps))
        .unwrap_or(0);
    let padding = PADDING.min(height / 4); // less if there's little room
    let mut scroll = app.view.scroll;
    if app.view.follow {
        // Show all of a todo that wraps, or if it's too tall, the cursor's part.
        let first = rows.iter().position(|r| r.line == cur.row).unwrap_or(0);
        let last = rows.iter().rposition(|r| r.line == cur.row).unwrap_or(0);
        let below = if last + 1 == rows.len() { padding } else { 0 };
        scroll = scroll_to(scroll, last + below, height).min(first);
        scroll = scroll_to(scroll, cursor_row, height);
    }
    scroll = scroll.min((rows.len() + padding).saturating_sub(height));

    let selected = match app.mode {
        Mode::Visual(anchor) => anchor.min(cur.row)..anchor.max(cur.row) + 1,
        _ => 0..0,
    };
    for (row, y) in rows.iter().skip(scroll).take(height).zip(area.y..) {
        let line = &doc.lines[row.line];
        let blank = line.text.is_empty() && line.indent.is_empty();
        let typing = app.mode == Mode::Insert && row.line == cur.row;
        let bullet = match row.x {
            _ if row.start > 0 || (blank && !typing) => " ",
            2 => "☐",
            4 => "•",
            _ => "◦",
        };
        let indent = row.x as u16;
        let bullet_area = Rect {
            y,
            height: 1,
            ..area
        };
        let text_area = Rect {
            x: area.x + indent.min(area.width),
            width: area.width.saturating_sub(indent),
            ..bullet_area
        };
        let text = &line.text[row.start..row.end];
        let bullet = format!("{}{bullet} ", " ".repeat(row.x - 2));
        frame.render_widget(Span::raw(bullet).fg(Color::Blue), bullet_area);
        app.widths
            .draw(frame.buffer_mut(), text_area, text, Style::new());
        if selected.contains(&row.line) {
            let columns = (row.x + app.widths.text(text)) as u16;
            let used = Rect {
                width: columns.min(area.width),
                ..bullet_area
            };
            frame.buffer_mut().set_style(used, Modifier::REVERSED);
        }
    }

    let visible = (scroll..scroll + height).contains(&cursor_row);
    if app.focus == Focus::Editor && visible && !matches!(app.mode, Mode::Command(_)) && !app.help {
        let row = &rows[cursor_row];
        let before = &doc.lines[row.line].text[row.start..cur.col];
        let x = row.x + app.widths.text(before);
        frame.set_cursor_position(Position::new(
            area.x + (x as u16).min(area.width.saturating_sub(1)),
            area.y + (cursor_row - scroll) as u16,
        ));
    }
    app.view.editor = area;
    app.view.rows = rows;
    app.view.scroll = scroll;
}

fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    if let Mode::Command(command) = &app.mode {
        frame.render_widget(format!(":{command}"), area);
        let x = (command.width() as u16 + 1).min(area.width.saturating_sub(1));
        frame.set_cursor_position(Position::new(area.x + x, area.y));
        return;
    }
    let (name, color) = match (&app.mode, app.focus) {
        _ if app.picker.is_some() => (" NEW ", Color::Green),
        (Mode::Insert, _) => (" INSERT ", Color::Green),
        (Mode::Visual(_), _) => (" SELECT ", Color::Magenta),
        (_, Focus::Sidebar) => (" LIST ", Color::Blue),
        _ => (" NORMAL ", Color::Blue),
    };
    let hints = match (&app.mode, app.focus) {
        _ if app.picker.is_some() => "Type to search  ↑ ↓ choose  Enter create  Esc cancel",
        (Mode::Insert, _) => "Enter new line  Tab indent  Esc done",
        (Mode::Visual(_), _) => "d cut  y copy  > < indent  Esc cancel",
        (_, Focus::Sidebar) if app.can_put() => {
            "j k choose  o new  p paste at the end  Enter edit  ? help  q quit"
        }
        (_, Focus::Sidebar) => {
            "j k choose  o new  Enter edit  N new file  ~ global  ? help  q quit"
        }
        _ => "o new  dd remove  u undo  Tab list  ? help  q quit",
    };
    let error = app.doc().and_then(|d| d.error.as_ref());
    let text = match (&app.message, error) {
        (Some(message), _) => Span::raw(message.as_str()).yellow(),
        (None, Some(error)) => Span::raw(error.as_str()).red(),
        (None, None) => Span::raw(hints).dim(),
    };
    let mode = Span::raw(name).fg(color).reversed().bold();
    frame.render_widget(Line::from(vec![mode, Span::raw(" "), text]), area);
}

fn draw_help(frame: &mut Frame) {
    let columns = HELP.lines().map(str::width).max().unwrap_or(0) as u16 + 4;
    let height = HELP.lines().count() as u16 + 2;
    let area = frame
        .area()
        .centered(Constraint::Length(columns), Constraint::Length(height));
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().blue())
        .title(" Keys ")
        .title_bottom(Line::from(format!(" todoz {VERSION} ")).right_aligned());
    frame.render_widget(Clear, area);
    frame.render_widget(&block, area);
    let inner = block.inner(area).inner(Margin::new(1, 0));
    frame.render_widget(Paragraph::new(HELP), inner);
    mend(frame.buffer_mut());
}

fn draw_picker(frame: &mut Frame, picker: &mut Picker, widths: &Widths) {
    let (columns, height) = PICKER;
    // Leave the hints on show, and somewhere to click to close it.
    let area = frame
        .area()
        .inner(Margin::new(2, 1))
        .centered(Constraint::Length(columns), Constraint::Length(height));
    let count = format!(" {}/{} ", picker.found.len(), picker.folders.len());
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().blue())
        .title(" New .todo.md in ")
        .title_bottom(Line::from(count).right_aligned());
    frame.render_widget(Clear, area);
    frame.render_widget(&block, area);
    let inner = block.inner(area).inner(Margin::new(1, 0));
    let [search, _, list] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .areas(inner);
    picker.area = area;
    picker.list = list;

    // Show the end of a long search, with room for the cursor.
    let room = usize::from(search.width).saturating_sub(3);
    let mut query = picker.query.as_str();
    while widths.text(query) > room {
        let first = query.graphemes(true).next().map_or(0, str::len);
        query = &query[first..];
    }
    let buffer = frame.buffer_mut();
    widths.draw(buffer, search, "> ", Style::new().blue().bold());
    let text = Rect {
        x: search.x + 2.min(search.width),
        width: search.width.saturating_sub(2),
        ..search
    };
    widths.draw(buffer, text, query, Style::new());

    let height = usize::from(list.height);
    picker.scroll = scroll_to(picker.scroll, picker.selected, height);
    let visible = picker.found.iter().enumerate().skip(picker.scroll);
    for ((i, found), y) in visible.take(height).zip(list.y..) {
        let row = Rect {
            y,
            height: 1,
            ..list
        };
        let name = widths.fit(&picker.folder(found).name, row.width.into());
        widths.draw(buffer, row, &name, Style::new());
        let mut x = row.x;
        for (i, g) in name.graphemes(true).enumerate() {
            let width = widths.grapheme(g) as u16;
            if found.matched.contains(&i) {
                let place = Rect { x, width, ..row }.intersection(row);
                buffer.set_style(place, Style::new().green().bold());
            }
            x += width;
        }
        if i == picker.selected {
            buffer.set_style(row, Modifier::REVERSED);
        }
    }
    if picker.found.is_empty() {
        frame.render_widget(Span::raw("No folders match").dim(), list);
    }
    mend(frame.buffer_mut());
    if !text.is_empty() {
        let x = text.x + widths.text(query) as u16;
        let x = x.min(text.right() - 1);
        frame.set_cursor_position(Position::new(x, text.y));
    }
}
