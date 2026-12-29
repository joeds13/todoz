//! Drives the whole app with key presses and checks the files and the screen.

use std::{fs, path::PathBuf};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{Terminal, backend::TestBackend};

use crate::{
    app::{App, Focus, Mode},
    ui,
};

struct Test {
    dir: tempfile::TempDir,
    app: App,
    terminal: Terminal<TestBackend>,
}

impl Test {
    /// Opens these files, with the first one ready to edit.
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in files {
            fs::create_dir_all(dir.path().join(name)).unwrap();
            fs::write(dir.path().join(name).join(".todo.md"), content).unwrap();
        }
        let mut app =
            App::new(dir.path().to_owned(), Some(&dir.path().join(".home")), None).unwrap();
        app.warning = None;
        app.focus = Focus::Editor;
        let terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        let mut test = Self { dir, app, terminal };
        test.draw();
        test
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name).join(".todo.md")
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    fn draw(&mut self) {
        let app = &mut self.app;
        self.terminal.draw(|frame| ui::draw(frame, app)).unwrap();
    }

    fn screen(&mut self) -> String {
        self.draw();
        self.terminal.backend().to_string()
    }

    fn press(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        self.app.handle(Event::Key(KeyEvent::new(code, modifiers)));
        self.draw();
    }

    /// Types keys, with `⎋` for Esc, `⏎` for Enter, `⇥` for Tab and `⌫` for
    /// Backspace.
    fn keys(&mut self, keys: &str) {
        for c in keys.chars() {
            let code = match c {
                '⎋' => KeyCode::Esc,
                '⏎' => KeyCode::Enter,
                '⇥' => KeyCode::Tab,
                '⌫' => KeyCode::Backspace,
                c => KeyCode::Char(c),
            };
            self.press(code, KeyModifiers::NONE);
        }
    }

    fn mouse(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        self.app.handle(Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }));
        self.draw();
    }

    fn click(&mut self, column: u16, row: u16) {
        self.mouse(MouseEventKind::Down(MouseButton::Left), column, row);
    }
}

/// Runs keys on a file and checks what's written.
#[track_caller]
fn check(before: &str, keys: &str, after: &str) {
    let mut test = Test::new(&[("a", before)]);
    test.keys(keys);
    assert_eq!(test.file("a"), after, "after {keys:?}");
}

#[test]
fn editing_writes_plain_lines() {
    check("", "ibuy milk⏎⇥oats⏎⏎bread⎋", "buy milk\n\toats\nbread\n");
    check("a\nb\n", "onew⎋", "a\nnew\nb\n");
    check("a\n\tb\n", "ofirst⎋", "a\n\tfirst\n\tb\n");
    check("a\n", "o⇥⎋", "a\n");
    check("a\nb\n", "o⏎⏎⎋ix⎋", "xa\nb\n");
    check("a\nb\n", "i⏎⎋", "a\nb\n");
    check("a\n\nb\n", "Dix⎋", "x\nb\n");
    check("a\nb\nc\n", "Djix⎋", "xb\nc\n");
    check("a\n", "Onew⎋", "new\na\n");
    check("a\nb\n", "j>>", "a\n\tb\n");
    check("a\n\tb\n", "j<<", "a\nb\n");
    check("abc\n", "A⌫⌫x⎋", "ax\n");
}

#[test]
fn vim_operators() {
    check("a\nb\nc\nd\n", "2dd", "c\nd\n");
    check("a\nb\nc\nd\n", "d2d", "c\nd\n");
    check("a\nb\nc\n", "ddp", "b\na\nc\n");
    check("a\nb\nc\n", "GddggP", "c\na\nb\n");
    check("a\nb\nc\n", "jdj", "a\n");
    check("a\nb\nc\n", "yyjp", "a\nb\na\nc\n");
    check("a\n\tb\n", "jccnew⎋", "a\n\tnew\n");
    check("a\nb\nc\n", "Vjd", "c\n");
    check("a\nb\nc\n", "Vj>", "\ta\n\tb\nc\n");
    check("a\n", "dd", "");
    check("one two three\n", "dw", "two three\n");
    check("one two three\n", "wcwX⎋", "one X three\n");
    check("a b\n", "cwX⎋", "X b\n");
    check("one two three\n", "de", " two three\n");
    check("one two three\n", "d2e", " three\n");
    check("one two three\n", "$db", "one two e\n");
    check("one two\n", "wD", "one \n");
    check("one two\n", "xx", "e two\n");
    check("ab\n", "ywP", "abab\n");
    check("a\nb c\n", "eex", "a\nb \n");
    check("a\nb\n", "ddu", "a\nb\n");
    check("a\n", "ihello ⎋u", "a\n");
    check("a\n", "gd", "a\n");
}

#[test]
fn redo_with_ctrl_r() {
    let mut test = Test::new(&[("a", "a\nb\n")]);
    test.keys("ddu");
    test.press(KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert_eq!(test.file("a"), "b\n");
}

#[test]
fn moving_around_never_writes() {
    let mut test = Test::new(&[("a", "a b\nd\n  c"), ("b", "x")]);
    test.keys("jjkhlwbeG0$ggyyVj⎋i⎋⇥jk⇥");
    assert_eq!(test.file("a"), "a b\nd\n  c");
    assert_eq!(test.file("b"), "x");
}

#[test]
fn any_keys_on_any_text_are_safe() {
    let keys: Vec<char> = "hjklwbe0$gGiaIAoOxDCdycpPuVN><⎋⎋⎋⏎⇥⌫23é".chars().collect();
    let mut seed = 7_u64;
    for _ in 0..60 {
        let mut test = Test::new(&[("a", "👩‍👩‍👧 é日本 x,y\n\n\tb\n \u{301}c\t\n"), ("b", "")]);
        for step in 0..200 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let random = (seed >> 33) as usize;
            if step % 9 == 0 {
                let kind = if random.is_multiple_of(2) {
                    MouseEventKind::Down(MouseButton::Left)
                } else {
                    MouseEventKind::Drag(MouseButton::Left)
                };
                test.mouse(kind, (random / 2 % 60) as u16, (random / 128 % 12) as u16);
            } else {
                test.keys(&keys[random % keys.len()].to_string());
            }
            let file = test.file("a");
            assert!(file.lines().all(|l| !l.trim().is_empty()), "{file:?}");
        }
    }
}

#[test]
fn shows_a_todo_list() {
    let long = "a todo that is too long to fit on one row\n\tsub-item\n\nlast\n";
    let mut test = Test::new(&[("one", long), ("two", "x\n")]);
    let screen = test.screen();
    for expected in [
        "☐ a todo that is too long to fit on one ",
        "  row ",
        "  • sub-item",
        "☐ last",
        "one           2",
        "two           1",
    ] {
        assert!(screen.contains(expected), "no {expected:?} in\n{screen}");
    }
}

#[test]
fn the_mouse_selects_files_and_places_the_cursor() {
    let mut test = Test::new(&[("a", "one\n\ttwo\n"), ("b", "three\n")]);
    let editor = test.app.view.editor;
    test.click(editor.x + 5, editor.y + 1);
    test.keys("iX⎋");
    assert_eq!(test.file("a"), "one\n\ttXwo\n");

    test.click(editor.x, editor.y);
    test.mouse(
        MouseEventKind::Drag(MouseButton::Left),
        editor.x,
        editor.y + 1,
    );
    assert_eq!(test.app.mode, Mode::Visual(0));

    let sidebar = test.app.view.sidebar;
    test.click(sidebar.x + 1, sidebar.y + 1);
    assert_eq!(test.app.current, 1);
    assert!(test.app.escapes.contains("]7;file://localhost"));
    test.click(sidebar.x + 1, sidebar.y + 5); // nothing there
    assert_eq!(test.app.current, 1);
}

#[test]
fn emoji_line_up_however_wide_the_terminal_draws_them() {
    for wide in [2, 6] {
        let mut test = Test::new(&[("a", "👩‍👩‍👧ab ❤️ c\n"), ("👍🏽", "")]);
        test.app.widths.learn("👩‍👩‍👧", wide);
        test.app.widths.learn("👍🏽", wide);
        test.terminal.clear().unwrap(); // as after measuring
        test.draw();
        let (editor, sidebar) = (test.app.view.editor, test.app.view.sidebar);
        let x = editor.x + 2 + wide as u16;
        let buffer = test.terminal.backend().buffer();
        assert_eq!(buffer[(x, editor.y)].symbol(), "a");
        assert_eq!(buffer[(x - 1, editor.y)].symbol(), " ");
        assert_eq!(buffer[(sidebar.right() - 2, sidebar.y + 1)].symbol(), "0");

        // Anywhere on the emoji is the emoji, and it's one character.
        test.click(x - 1, editor.y);
        assert_eq!(test.app.docs[0].cur.col, 0);
        test.keys("l");
        test.terminal
            .backend_mut()
            .assert_cursor_position((x, editor.y));
        test.keys("x0x");
        assert_eq!(test.file("a"), "b ❤️ c\n");
        test.keys("$bi👍🏽⌫⎋");
        assert_eq!(test.file("a"), "b ❤️ c\n");
    }
}

#[test]
fn the_wheel_scrolls_and_typing_comes_back() {
    let content: String = (0..50).map(|i| format!("todo {i}\n")).collect();
    let mut test = Test::new(&[("a", &content)]);
    let editor = test.app.view.editor;
    for _ in 0..30 {
        test.mouse(MouseEventKind::ScrollDown, editor.x, editor.y);
    }
    assert!(test.screen().contains("todo 49"));
    test.keys("j");
    assert!(test.screen().contains("todo 1 "));
}

#[test]
fn wrapped_todos_are_shown_whole_with_room_below() {
    let long = "words that wrap ".repeat(6) + "END\n";
    let content = "short\n".repeat(9) + &long + "middle\n" + &long;
    let mut test = Test::new(&[("a", &content)]);
    let height = usize::from(test.app.view.editor.height);

    // On the first row of a wrapped todo, its last row is in view.
    test.keys("9j");
    let end = |test: &Test, line| {
        let rows = &test.app.view.rows;
        let last = rows.iter().rposition(|r| r.line == line).unwrap();
        last - test.app.view.scroll
    };
    assert_eq!(end(&test, 9), height - 1);
    assert!(test.screen().contains("END"));

    // The last one has empty rows below it, by key or by wheel.
    test.keys("G");
    assert_eq!(end(&test, 11), height - 3);
    test.keys("gg");
    let editor = test.app.view.editor;
    for _ in 0..20 {
        test.mouse(MouseEventKind::ScrollDown, editor.x, editor.y);
    }
    assert_eq!(end(&test, 11), height - 3);

    // One that's taller than the window still follows the cursor.
    let mut test = Test::new(&[("a", &("word ".repeat(200) + "END\n"))]);
    test.keys("$");
    assert!(test.screen().contains("END"));
    test.keys("0");
    assert_eq!(test.app.view.scroll, 0);
}

#[test]
fn edits_from_elsewhere_are_kept() {
    let mut test = Test::new(&[("a", "a\nb\n"), ("b", "x\n")]);
    test.keys("jA");
    fs::write(test.path("a"), "new\na\nb\n").unwrap();
    test.keys("!");
    assert_eq!(test.file("a"), "new\na\nb!\n");

    // The todo being deleted has gone, so nothing else should be.
    test.keys("⎋d");
    fs::write(test.path("a"), "new\n").unwrap();
    test.keys("d");
    assert_eq!(test.file("a"), "new\n");

    fs::remove_file(test.path("a")).unwrap();
    test.app.tick();
    assert_eq!(test.app.docs.len(), 1);
    assert!(!test.path("a").exists());

    fs::create_dir(test.dir.path().join("c")).unwrap();
    fs::write(test.path("c"), "y\n").unwrap();
    test.app.handle(Event::FocusGained);
    assert_eq!(test.app.docs.len(), 2);
}

#[test]
fn the_global_list_opens_from_anywhere() {
    let mut test = Test::new(&[("a", "a\n"), ("b", "b\n")]);
    test.keys("~");
    assert_eq!(test.app.current, 0);
    assert!(test.screen().contains("no ~/.todo.md"));

    fs::create_dir(test.dir.path().join(".home")).unwrap();
    fs::write(test.path(".home"), "everywhere\n\nelse\n").unwrap();
    test.keys("⇥j~A!⎋");
    assert_eq!(test.file(".home"), "everywhere!\nelse\n");
    let screen = test.screen();
    assert!(screen.contains("global        2"), "{screen}");
    assert_eq!(test.app.docs.len(), 3);

    // Running inside a repo opens that. The home folder isn't a repo, so
    // running below it doesn't count as being in the global list's.
    let (root, home) = (test.dir.path(), test.dir.path().join(".home"));
    let app = App::new(root.into(), Some(&home), Some(&root.join("b/src"))).unwrap();
    assert_eq!((app.current, app.focus), (2, Focus::Editor));
    let app = App::new(root.into(), Some(&home), Some(&home.join("x"))).unwrap();
    assert_eq!((app.current, app.focus), (0, Focus::Sidebar));
}

#[test]
fn o_in_the_list_adds_a_todo_at_the_end() {
    let mut test = Test::new(&[("a", "a\n"), ("b", "x\n\ty\n"), ("c", "")]);
    test.keys("⇥jo");
    assert_eq!(
        (test.app.mode.clone(), test.app.focus),
        (Mode::Insert, Focus::Editor)
    );
    test.keys("new⎋"); // a todo, not another sub-item
    assert_eq!(test.file("b"), "x\n\ty\nnew\n");
    test.keys("u");
    assert_eq!(test.file("b"), "x\n\ty\n");

    test.keys("⇥jo");
    assert_eq!(test.app.docs[2].lines.len(), 1);
    test.keys("first⎋");
    assert_eq!(test.file("c"), "first\n");
    test.keys("⇥o⎋"); // nothing typed
    assert_eq!(test.file("c"), "first\n");
    assert_eq!(test.file("a"), "a\n");
}

#[test]
fn todos_move_between_files() {
    let files = [("a", "one\n\ttwo\n\t\tthree\nfour\n"), ("b", "x\n  y\n")];

    // From the list, at the end, and indented as that file is.
    let mut test = Test::new(&files);
    test.keys("dd⇥j");
    assert!(test.screen().contains("p paste"));
    test.keys("p");
    assert_eq!(test.file("a"), "four\n");
    assert_eq!(test.file("b"), "x\n  y\none\n  two\n    three\n");
    assert!(test.screen().contains("• two"));

    // In the todos, below the cursor. Undo is separate for each file.
    let mut test = Test::new(&files);
    test.keys("jdd⇥j⏎p");
    assert_eq!(test.file("b"), "x\n  two\n    three\n  y\n");
    test.keys("u⇥k⏎u");
    assert_eq!(
        (test.file("a"), test.file("b")),
        (files[0].1.into(), files[1].1.into())
    );

    // With the mouse, into an empty file.
    let mut test = Test::new(&[("a", "one\n  two\nthree\n"), ("b", "")]);
    let (editor, sidebar) = (test.app.view.editor, test.app.view.sidebar);
    test.click(editor.x, editor.y);
    test.mouse(
        MouseEventKind::Drag(MouseButton::Left),
        editor.x,
        editor.y + 1,
    );
    test.keys("d");
    test.click(sidebar.x + 1, sidebar.y + 1);
    test.keys("p");
    assert_eq!(
        (test.file("a"), test.file("b")),
        ("three\n".into(), "one\n  two\n".into())
    );
}

#[test]
fn sub_items_go_with_their_todo() {
    let list = "a\n\tb\n\t\tc\n\td\ne\n\tf\n";
    check(list, "dd", "e\n\tf\n");
    check(list, "ddp", "e\n\tf\na\n\tb\n\t\tc\n\td\n");
    check(list, "yyGp", &format!("{list}a\n\tb\n\t\tc\n\td\n"));
    check(list, "Vd", "e\n\tf\n");
    check(list, "jdd", "a\n\td\ne\n\tf\n"); // c is b's own sub-item
    check(list, "jjdd", "a\n\tb\n\td\ne\n\tf\n");
    check(list, "jjjdd", "a\n\tb\n\t\tc\ne\n\tf\n");
    check(list, "jjjVjd", "a\n\tb\n\t\tc\n"); // the selection ends on e, so f goes too

    // Pasting doesn't come between a todo and its sub-items either.
    check(list, "4jddggp", list);
    check(list, "4jddggjp", list);
    check(list, "4jddgg3jP", "e\n\tf\na\n\tb\n\t\tc\n\td\n");
    check(list, "Gddggp", "a\n\tf\n\tb\n\t\tc\n\td\ne\n");
    check(list, "ccX⎋", "X\n\tb\n\t\tc\n\td\ne\n\tf\n");
}

#[test]
fn putting_back_the_only_sub_item_keeps_its_indentation() {
    check("a\n  b\n", "jddp", "a\n  b\n");
}

#[test]
fn pasting_and_copying() {
    let mut test = Test::new(&[("a", "a\n")]);
    test.keys("o");
    test.app.handle(Event::Paste("b\n\tc\n".into()));
    assert_eq!(test.file("a"), "a\nb\n\tc\n");
    test.app.escapes.clear();
    test.keys("⎋ggyy");
    assert!(test.app.escapes.contains("]52;c;YQo="));
}

#[test]
fn shortcuts_dont_type_and_quitting_works() {
    let mut test = Test::new(&[("a", "a\n")]);
    test.keys("i");
    test.press(KeyCode::Char('s'), KeyModifiers::SUPER);
    test.press(KeyCode::Char('['), KeyModifiers::CONTROL);
    assert_eq!(test.app.mode, Mode::Normal);
    assert_eq!(test.file("a"), "a\n");
    test.keys(":w⏎");
    assert!(!test.app.quit);
    test.keys(":q⏎");
    assert!(test.app.quit);
}

#[test]
fn creates_a_file_in_a_chosen_folder() {
    let mut test = Test::new(&[("a", "a\n")]);
    for dir in ["repo", "other/src", "日本/docs"] {
        fs::create_dir_all(test.dir.path().join(dir)).unwrap();
    }
    test.keys("N");
    let screen = test.screen();
    assert!(screen.contains("New .todo.md in"), "{screen}");
    assert!(screen.contains(" 5/5 "), "{screen}"); // "a" already has one
    test.keys("zz");
    assert!(test.screen().contains("No folders match"));
    test.keys("⏎⎋"); // nothing to create, then cancel
    assert!(test.app.picker.is_none());
    assert_eq!(test.app.docs.len(), 1);
    assert_eq!(test.file("a"), "a\n");

    test.keys("Nrpx⌫⏎");
    assert_eq!(test.file("repo"), "");
    assert_eq!(test.app.mode, Mode::Insert);
    test.keys("first⏎second⎋");
    assert_eq!(test.file("repo"), "first\nsecond\n");

    // From the list, and with a click.
    test.keys("⇥Nsrc");
    let list = test.app.picker.as_ref().unwrap().list;
    test.click(list.x, list.y + 1); // below the only match
    assert!(test.app.picker.is_some());
    test.click(list.x, list.y);
    test.keys("clicked");
    assert_eq!(test.file("other/src"), "clicked\n");

    // A click outside closes it.
    test.keys("⎋N");
    test.click(0, 11);
    assert!(test.app.picker.is_none());
}

#[test]
fn creating_never_replaces_a_file() {
    let mut test = Test::new(&[("a", "a\n")]);
    fs::create_dir(test.dir.path().join("b")).unwrap();
    test.keys("N");
    fs::write(test.path("b"), "already here\n").unwrap();
    test.keys("⏎");
    assert_eq!(test.app.mode, Mode::Normal);
    assert_eq!(test.file("b"), "already here\n");
    assert!(test.screen().contains("☐ already here"));

    // The folder went away.
    fs::create_dir(test.dir.path().join("c")).unwrap();
    test.keys("N");
    fs::remove_dir(test.dir.path().join("c")).unwrap();
    test.keys("⏎");
    assert!(test.screen().contains("Can't create"));
}

#[test]
fn works_without_files_or_room() {
    let mut test = Test::new(&[]);
    test.keys("jkddiox⎋p⇥jG?");
    assert!(test.screen().contains("Keys"));
    test.keys("?");
    assert!(test.screen().contains("No .todo.md files"));

    let mut test = Test::new(&[("a", "some words\n")]);
    test.app.warning = Some("a long warning about something".into());
    for (width, height) in [(1, 1), (3, 2), (8, 4), (20, 6)] {
        test.terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        test.app.help = !test.app.help;
        test.draw();
        test.click(width - 1, height - 1);
        test.app.help = false;
        test.keys("Nab⎋");
    }
}
