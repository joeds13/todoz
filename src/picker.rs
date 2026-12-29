//! The dialog for choosing a folder to create a todo file in, searched as in fzf.

use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
};

use ratatui::layout::{Position, Rect};
use unicode_segmentation::UnicodeSegmentation;

const MATCH: i32 = 16;
/// For a character that starts a word or a folder's name.
const START: i32 = 8;
/// For a character straight after the one matched before it. Otherwise each
/// character in between costs one.
const ADJACENT: i32 = 8;

pub struct Folder {
    pub path: PathBuf,
    /// Relative to the root.
    pub name: String,
}

pub struct Found {
    folder: usize,
    /// Which characters of the name matched, for highlighting.
    pub matched: Vec<usize>,
}

pub struct Picker {
    pub folders: Vec<Folder>,
    pub query: String,
    /// The folders that match, best first.
    pub found: Vec<Found>,
    pub selected: usize,
    pub scroll: usize,
    /// Where the dialog and its list were last drawn.
    pub area: Rect,
    pub list: Rect,
}

impl Picker {
    pub fn new(root: &Path, paths: Vec<PathBuf>) -> Self {
        let folder = |path: PathBuf| {
            let name = path.strip_prefix(root).unwrap_or(&path);
            let name = name.to_string_lossy().into_owned();
            Folder { path, name }
        };
        let mut folders: Vec<_> = paths.into_iter().map(folder).collect();
        // Repos before the folders inside them.
        folders.sort_by_cached_key(|f| (f.path.components().count(), f.name.to_lowercase()));
        let mut picker = Self {
            folders,
            query: String::new(),
            found: Vec::new(),
            selected: 0,
            scroll: 0,
            area: Rect::default(),
            list: Rect::default(),
        };
        picker.search();
        picker
    }

    /// Call after changing the query.
    pub fn search(&mut self) {
        let mut found: Vec<_> = self
            .folders
            .iter()
            .enumerate()
            .filter_map(|(folder, f)| {
                let (score, matched) = fuzzy(&f.name, &self.query)?;
                // With nothing to search for, keep the order.
                let length = if matched.is_empty() { 0 } else { f.name.len() };
                Some(((Reverse(score), length), Found { folder, matched }))
            })
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        self.found = found.into_iter().map(|(_, found)| found).collect();
        self.selected = 0;
        self.scroll = 0;
    }

    pub fn folder(&self, found: &Found) -> &Folder {
        &self.folders[found.folder]
    }

    pub fn chosen(&self) -> Option<&Folder> {
        self.found.get(self.selected).map(|f| self.folder(f))
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index.min(self.found.len().saturating_sub(1));
    }

    /// The match drawn at a position on screen.
    pub fn hit(&self, at: Position) -> Option<usize> {
        let index = usize::from(at.y.checked_sub(self.list.y)?) + self.scroll;
        (self.list.contains(at) && index < self.found.len()).then_some(index)
    }
}

/// How well a name matches, and which of its characters did. Every word of the
/// query has to be in it, in any order and with gaps. Case only matters for
/// words with capitals.
fn fuzzy(name: &str, query: &str) -> Option<(i32, Vec<usize>)> {
    let exact: Vec<&str> = name.graphemes(true).collect();
    let lower: Vec<String> = exact.iter().map(|g| g.to_lowercase()).collect();
    let lower: Vec<&str> = lower.iter().map(String::as_str).collect();
    let (mut score, mut matched) = (0, Vec::new());
    for word in query.split_whitespace() {
        let capitals = word.chars().any(char::is_uppercase);
        let word: Vec<&str> = word.graphemes(true).collect();
        let (points, places) = best(&exact, if capitals { &exact } else { &lower }, &word)?;
        score += points;
        matched.extend(places);
    }
    Some((score, matched))
}

/// The best way to find a word's characters in order in `text`. `name` is the
/// same text with its capitals.
fn best(name: &[&str], text: &[&str], word: &[&str]) -> Option<(i32, Vec<usize>)> {
    // For each character of the word, the best score with it at each place, and
    // where the character before it was.
    let mut rows: Vec<Vec<Option<(i32, usize)>>> = Vec::new();
    for wanted in word {
        let above = rows.last();
        let mut row = vec![None; text.len()];
        let mut gap: Option<(i32, usize)> = None;
        for i in 0..text.len() {
            let mut before = Some((0, i));
            if let Some(above) = above {
                let last = i.checked_sub(1).and_then(|k| Some((above[k]?.0, k)));
                before = gap.max(last.map(|(score, k)| (score + ADJACENT, k)));
                gap = gap.max(last).map(|(score, k)| (score - 1, k));
            }
            if text[i] == *wanted
                && let Some((score, k)) = before
            {
                let start = if starts_word(name, i) { START } else { 0 };
                row[i] = Some((score + MATCH + start, k));
            }
        }
        rows.push(row);
    }
    let ends = rows.last()?.iter().enumerate();
    // The earliest of equals.
    let (score, Reverse(mut at)) = ends
        .filter_map(|(i, end)| Some((end.as_ref()?.0, Reverse(i))))
        .max()?;
    let mut places = Vec::new();
    for row in rows.iter().rev() {
        places.push(at);
        at = row[at]?.1;
    }
    Some((score, places))
}

fn starts_word(name: &[&str], i: usize) -> bool {
    let is = |g: &str, test: fn(char) -> bool| g.chars().next().is_some_and(test);
    let Some(before) = i.checked_sub(1).map(|i| name[i]) else {
        return true;
    };
    !is(before, char::is_alphanumeric)
        || (is(name[i], char::is_uppercase) && !is(before, char::is_uppercase))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(names: &[&str], query: &str) -> Vec<String> {
        let paths = names.iter().map(|n| Path::new("/r").join(n)).collect();
        let mut picker = Picker::new(Path::new("/r"), paths);
        picker.query = query.into();
        picker.search();
        let name = |f| picker.folder(f).name.clone();
        picker.found.iter().map(name).collect()
    }

    #[test]
    fn lists_repos_first() {
        let names = ["b/src", "b", "A/docs", "A"];
        assert_eq!(search(&names, ""), ["A", "b", "A/docs", "b/src"]);
        assert_eq!(search(&names, " "), ["A", "b", "A/docs", "b/src"]);
    }

    #[test]
    fn puts_the_best_match_first() {
        // Starts of words, then runs of characters, then shorter names.
        let names = ["thatcher", "home_assistant", "home-assistant/www"];
        assert_eq!(
            search(&names, "ha"),
            ["home_assistant", "home-assistant/www", "thatcher"]
        );
        assert_eq!(search(&["t/o/d/o", "todoz", "x/todo"], "todo")[0], "todoz");
        assert_eq!(search(&["tabletris", "BattleTris"], "bt")[0], "BattleTris");
        assert_eq!(search(&["rush", "rush/src"], "src rush"), ["rush/src"]);
        assert_eq!(search(&["rush"], "rushx").len(), 0);
    }

    #[test]
    fn capitals_only_match_capitals() {
        let names = ["lab", "Lab"];
        assert_eq!(search(&names, "lab").len(), 2);
        assert_eq!(search(&names, "Lab"), ["Lab"]);
    }

    #[test]
    fn says_which_characters_matched() {
        let places = |name, query| {
            let (_, mut places) = fuzzy(name, query).unwrap();
            places.sort_unstable();
            places
        };
        assert_eq!(places("a-xab", "ab"), [3, 4]);
        assert_eq!(places("👩‍👩‍👧 日本", "本"), [3]);
        assert_eq!(places("ÉCOLE", "éc"), [0, 1]);
    }
}
