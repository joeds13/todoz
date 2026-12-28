//! Terminal features beyond drawing. These are standard escape sequences that
//! Ghostty supports; terminals that don't know one ignore it.

use std::{fmt::Write as _, io, path::Path};

use crossterm::{
    Command,
    clipboard::CopyToClipboard,
    cursor::{self, MoveTo, SetCursorStyle, Show},
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute, queue,
    style::Print,
    terminal::{
        EnterAlternateScreen, LeaveAlternateScreen, SetTitle, disable_raw_mode, enable_raw_mode,
    },
};

/// Sets the terminal up, and puts it back when dropped or on a panic.
pub struct Session;

impl Session {
    pub fn start() -> io::Result<Self> {
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            hook(info);
        }));
        enable_raw_mode()?;
        let session = Self;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            EnableFocusChange,
            // Kitty keyboard protocol: Esc acts at once and Ctrl-H isn't Backspace.
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES),
        )?;
        Ok(session)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        restore();
    }
}

fn restore() {
    let mut reset = String::new();
    pointer(&mut reset, "default");
    if let Ok(dir) = std::env::current_dir() {
        working_dir(&mut reset, &dir);
    }
    title(&mut reset, "");
    let _ = execute!(
        io::stdout(),
        PopKeyboardEnhancementFlags,
        DisableFocusChange,
        DisableBracketedPaste,
        DisableMouseCapture,
        SetCursorStyle::DefaultUserShape,
        Print(reset),
        LeaveAlternateScreen,
        Show,
    );
    let _ = disable_raw_mode();
}

/// Finds how wide a character is by writing it and seeing how far the cursor
/// goes. This leaves it on the top row, for the caller to clear.
pub fn measure(grapheme: &str) -> io::Result<Option<usize>> {
    let mut out = io::stdout();
    queue!(out, MoveTo(0, 0), Print(grapheme))?;
    let (column, row) = cursor::position()?;
    Ok((row == 0).then_some(column.into()))
}

fn push(out: &mut String, command: &impl Command) {
    // Writing to a String can't fail.
    let _ = command.write_ansi(out);
}

pub fn title(out: &mut String, title: &str) {
    let clean: String = title.chars().filter(|c| !c.is_control()).collect();
    push(out, &SetTitle(clean));
}

/// OSC 52: copies to the system clipboard, over SSH too.
pub fn copy(out: &mut String, text: &str) {
    push(out, &CopyToClipboard::to_clipboard_from(text));
}

/// A bar while typing and a block otherwise.
pub fn cursor(out: &mut String, bar: bool) {
    let style = if bar {
        SetCursorStyle::SteadyBar
    } else {
        SetCursorStyle::SteadyBlock
    };
    push(out, &style);
}

/// OSC 22: the mouse pointer's shape.
pub fn pointer(out: &mut String, shape: &str) {
    let _ = write!(out, "\x1b]22;{shape}\x1b\\");
}

/// OSC 7: the working directory, which new Ghostty splits and tabs open in.
pub fn working_dir(out: &mut String, dir: &Path) {
    out.push_str("\x1b]7;file://localhost");
    for byte in dir.as_os_str().as_encoded_bytes() {
        match byte {
            b'/' | b'-' | b'_' | b'.' | b'~' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => {
                out.push(*byte as char);
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out.push_str("\x1b\\");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_dir_is_an_escaped_url() {
        let mut out = String::new();
        working_dir(&mut out, Path::new("/a b/é"));
        assert_eq!(out, "\x1b]7;file://localhost/a%20b/%C3%A9\x1b\\");
    }
}
