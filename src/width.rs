//! How many columns text takes up on screen.
//!
//! Terminals disagree about characters made of several code points. A family
//! emoji takes two columns in Ghostty, but six in terminals that draw each person
//! separately. Being wrong puts the cursor and the rest of the row out of place,
//! so the terminal is asked about each one the first time it's seen.

use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU16,
};

use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::{Position, Rect},
    style::Style,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Marks cells covered by the character to their left. It differs from a space so
/// that ratatui redraws them once the character has gone.
const COVERED: &str = "";

#[derive(Default)]
pub struct Widths {
    /// What the terminal said.
    known: HashMap<String, usize>,
}

impl Widths {
    pub fn learn(&mut self, grapheme: &str, width: usize) {
        self.known.insert(grapheme.to_owned(), width);
    }

    /// The characters in `text` to ask the terminal about.
    pub fn unknown<'a>(&self, text: &'a str, found: &mut HashSet<&'a str>) {
        if !text.is_ascii() {
            let unsure = |g: &&str| unsure(g) && !self.known.contains_key(*g);
            found.extend(text.graphemes(true).filter(unsure));
        }
    }

    pub fn grapheme(&self, grapheme: &str) -> usize {
        if shown(grapheme) == " " {
            return 1;
        }
        let known = self.known.get(grapheme).copied();
        known.unwrap_or_else(|| grapheme.width())
    }

    pub fn text(&self, text: &str) -> usize {
        text.graphemes(true).map(|g| self.grapheme(g)).sum()
    }

    /// The byte offset in `text` of the character drawn `x` columns along.
    pub fn column_at(&self, text: &str, x: usize) -> usize {
        let mut end = 0;
        for (i, g) in text.grapheme_indices(true) {
            end += self.grapheme(g);
            if end > x {
                return i;
            }
        }
        text.len()
    }

    /// Splits text into rows of `max` columns, between words where possible.
    /// Spaces at the end of a row may go past the edge.
    pub fn wrap(&self, text: &str, max: usize) -> Vec<(usize, usize)> {
        let mut rows = Vec::new();
        let (mut start, mut used, mut word) = (0, 0, 0);
        for (i, g) in text.grapheme_indices(true) {
            let space = g.chars().all(char::is_whitespace);
            let width = self.grapheme(g);
            if !space && used + width > max && i > start {
                let end = if word > start { word } else { i };
                rows.push((start, end));
                start = end;
                used = self.text(&text[start..i]);
            }
            used += width;
            if space {
                word = i + g.len();
            }
        }
        rows.push((start, text.len()));
        rows
    }

    /// Shortens text to fit, ending it with an ellipsis.
    pub fn fit(&self, text: &str, max: usize) -> String {
        if self.text(text) <= max {
            return text.to_owned();
        }
        let end = self.column_at(text, max.saturating_sub(1));
        format!("{}…", &text[..end])
    }

    /// Draws text on the first row of `area`, as far as it fits.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect, text: &str, style: Style) {
        let area = area.intersection(buffer.area);
        if area.is_empty() {
            return;
        }
        let mut x = area.x;
        for g in text.graphemes(true) {
            let width = self.grapheme(g) as u16;
            if width > area.right() - x {
                break;
            }
            let Some(forced) = NonZeroU16::new(width) else {
                continue; // invisible
            };
            for covered in x + 1..x + width {
                buffer[(covered, area.y)]
                    .set_symbol(COVERED)
                    .set_style(style);
            }
            let cell = &mut buffer[(x, area.y)];
            cell.set_symbol(shown(g)).set_style(style);
            if !g.is_ascii() {
                cell.set_diff_option(CellDiffOption::ForcedWidth(forced));
            }
            x += width;
        }
    }
}

/// Blanks characters that something has been drawn over part of.
pub fn mend(buffer: &mut Buffer) {
    let area = buffer.area;
    for y in area.top()..area.bottom() {
        let mut x = area.x;
        while x < area.right() {
            let mut width = 1;
            if let CellDiffOption::ForcedWidth(forced) = buffer[(x, y)].diff_option {
                width = forced.get();
            }
            let end = (x + width).min(area.right());
            let whole = (x + 1..end).all(|x| buffer[(x, y)].symbol() == COVERED);
            let cell = &mut buffer[Position::new(x, y)];
            if !whole || cell.symbol() == COVERED {
                cell.set_symbol(" ").set_diff_option(CellDiffOption::None);
            }
            x = if whole { end } else { x + 1 };
        }
    }
}

/// Whether terminals might disagree about a character's width: it's made of
/// several code points, or is an emoji that they may be too old to know.
fn unsure(grapheme: &str) -> bool {
    let mut chars = grapheme.chars();
    let first = chars.next();
    shown(grapheme) != " "
        && !grapheme.is_ascii()
        && (chars.next().is_some() || first.is_some_and(|c| c >= '\u{1f000}'))
}

/// What to draw for a character: a space for those that would upset the layout.
fn shown(grapheme: &str) -> &str {
    let blank = |c: char| c.is_control() || matches!(c, '\u{ad}' | '\u{2028}' | '\u{2029}');
    if grapheme.chars().any(blank) {
        " "
    } else {
        grapheme
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "👩‍👩‍👧";

    fn wrapped(text: &str, max: usize) -> Vec<&str> {
        let rows = Widths::default().wrap(text, max);
        rows.into_iter().map(|(a, b)| &text[a..b]).collect()
    }

    #[test]
    fn wraps_between_words() {
        assert_eq!(wrapped("", 5), [""]);
        assert_eq!(wrapped("one two three", 7), ["one two ", "three"]);
        assert_eq!(wrapped("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrapped("a bcdefgh", 4), ["a ", "bcde", "fgh"]);
        assert_eq!(wrapped("日本語", 4), ["日本", "語"]);
        assert_eq!(wrapped("日", 1), ["日"]);
        assert_eq!(wrapped("👩‍👩‍👧👍🏽❤️", 4), ["👩‍👩‍👧👍🏽", "❤️"]);
    }

    #[test]
    fn finds_the_character_under_the_mouse() {
        let widths = Widths::default();
        for (x, col) in [(0, 0), (2, 1), (3, 4), (9, 5)] {
            assert_eq!(widths.column_at("a日b", x), col);
        }
    }

    #[test]
    fn long_names_are_shortened() {
        let widths = Widths::default();
        assert_eq!(widths.fit("todoz", 5), "todoz");
        assert_eq!(widths.fit("todoz", 4), "tod…");
        assert_eq!(widths.fit("👍👍👍", 5), "👍👍…");
    }

    #[test]
    fn asks_only_about_what_varies() {
        let mut widths = Widths::default();
        let ask = |widths: &Widths, text| {
            let mut found = HashSet::new();
            widths.unknown(text, &mut found);
            found.len()
        };
        assert_eq!(ask(&widths, "plain, “quoted” … é 日本 ☐ \u{ad}\t"), 0);
        assert_eq!(ask(&widths, "👩‍👩‍👧👩‍👩‍👧 👍 ❤️ e\u{301} 🇬🇧"), 5);
        widths.learn(FAMILY, 6);
        assert_eq!(ask(&widths, FAMILY), 0);
        assert_eq!(widths.text("a👩‍👩‍👧b"), 8);
    }

    #[test]
    fn redraws_everything_a_wide_character_covered() {
        let mut widths = Widths::default();
        widths.learn(FAMILY, 6);
        let area = Rect::new(0, 0, 10, 1);
        let mut before = Buffer::empty(area);
        widths.draw(&mut before, area, "👩‍👩‍👧|", Style::new());
        let first = Buffer::empty(area);
        let drawn: Vec<_> = first
            .diff_iter(&before)
            .map(|(x, _, c)| (x, c.symbol()))
            .collect();
        assert_eq!(drawn, [(0, FAMILY), (6, "|")]);

        let mut after = Buffer::empty(area);
        widths.draw(&mut after, area, "a", Style::new());
        assert_eq!(before.diff_iter(&after).count(), 7);

        // Something drawn over the end of it.
        before[(5, 0)].reset();
        before[(5, 0)].set_symbol("x");
        mend(&mut before);
        let text: String = (0..7).map(|x| before[(x, 0)].symbol()).collect();
        assert_eq!(text, "     x|");
    }
}
