//! Finds the todo files below a root folder, and folders without one.

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

pub const FILE_NAME: &str = ".todo.md";

/// Dependency and build folders: big, and never where a todo file lives.
const SKIP: [&str; 5] = ["node_modules", "target", "vendor", "dist", "__pycache__"];

/// Every `.todo.md` below `root`, sorted by folder.
pub fn find(root: &Path) -> io::Result<Vec<PathBuf>> {
    let (mut files, _) = walk(root)?;
    files.sort_by_key(|path| {
        path.parent()
            .map_or_default(|p| p.to_string_lossy().to_lowercase())
    });
    Ok(files)
}

/// Every folder below `root` that doesn't have a `.todo.md`.
pub fn folders(root: &Path) -> io::Result<Vec<PathBuf>> {
    let (files, mut folders) = walk(root)?;
    let used: HashSet<_> = files.iter().filter_map(|file| file.parent()).collect();
    folders.retain(|folder| !used.contains(folder.as_path()));
    Ok(folders)
}

/// The todo files and the folders below `root`. Hidden folders, symlinked
/// folders and those in `SKIP` are left out.
fn walk(root: &Path) -> io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    let mut entries = fs::read_dir(root)?.flatten().collect::<Vec<_>>();
    while let Some(entry) = entries.pop() {
        let name = entry.file_name();
        let path = entry.path();
        if name == FILE_NAME {
            if path.is_file() {
                files.push(path);
            }
        } else if entry.file_type().is_ok_and(|t| t.is_dir())
            && !name.to_string_lossy().starts_with('.')
            && !SKIP.iter().any(|skip| name == *skip)
        {
            // A folder that can't be read is left out rather than stopping the search.
            entries.extend(fs::read_dir(&path).into_iter().flatten().flatten());
            folders.push(path);
        }
    }
    Ok((files, folders))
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
        let names = |paths: Vec<PathBuf>| -> Vec<String> {
            let name = |p: &PathBuf| p.strip_prefix(root.path()).unwrap().display().to_string();
            paths.iter().map(name).collect()
        };
        let files = names(find(root.path()).unwrap());
        assert_eq!(files, ["A/nested/.todo.md", "b/.todo.md"]);
        let mut folders = names(folders(root.path()).unwrap());
        folders.sort();
        assert_eq!(folders, ["A", "c", "d", "empty"]);
    }

    #[test]
    fn missing_root_is_an_error() {
        assert!(find(Path::new("/no/such/folder")).is_err());
    }
}
