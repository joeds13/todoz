//! Finds the todo files below a root folder.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const FILE_NAME: &str = ".todo.md";

/// Dependency and build folders: big, and never where a todo file lives.
const SKIP: [&str; 5] = ["node_modules", "target", "vendor", "dist", "__pycache__"];

/// Every `.todo.md` below `root`, sorted by folder. Hidden folders, symlinked
/// folders and those in `SKIP` aren't searched.
pub fn find(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut entries = fs::read_dir(root)?.flatten().collect::<Vec<_>>();
    while let Some(entry) = entries.pop() {
        let name = entry.file_name();
        let path = entry.path();
        if name == FILE_NAME {
            if path.is_file() {
                found.push(path);
            }
        } else if entry.file_type().is_ok_and(|t| t.is_dir())
            && !name.to_string_lossy().starts_with('.')
            && !SKIP.iter().any(|skip| name == *skip)
        {
            // A folder that can't be read is left out rather than stopping the search.
            entries.extend(fs::read_dir(path).into_iter().flatten().flatten());
        }
    }
    found.sort_by_key(|path| {
        path.parent()
            .map_or_default(|p| p.to_string_lossy().to_lowercase())
    });
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_nested_files_and_skips_noise() {
        let root = tempfile::tempdir().unwrap();
        for dir in ["b", "A/nested", "c/node_modules/x", "d/.hidden", "empty"] {
            fs::create_dir_all(root.path().join(dir)).unwrap();
            if dir != "empty" {
                fs::write(root.path().join(dir).join(FILE_NAME), "x\n").unwrap();
            }
        }
        let found = find(root.path()).unwrap();
        let names: Vec<_> = found
            .iter()
            .map(|p| p.parent().unwrap().strip_prefix(root.path()).unwrap())
            .collect();
        assert_eq!(names, [Path::new("A/nested"), Path::new("b")]);
    }

    #[test]
    fn missing_root_is_an_error() {
        assert!(find(Path::new("/no/such/folder")).is_err());
    }
}
