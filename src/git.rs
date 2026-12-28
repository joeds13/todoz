//! Checks that git ignores todo files everywhere.

use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

use ignore::gitignore::GitignoreBuilder;

use crate::scan::FILE_NAME;

/// A warning to show if the global git ignore file doesn't cover todo files.
pub fn ignore_warning() -> Option<String> {
    let file = excludes_file()?;
    (!ignores_todos(&file)).then(|| {
        format!(
            "{FILE_NAME} isn't in your global git ignore, so it could be committed. Add it to {}",
            file.display()
        )
    })
}

/// Where git looks for global ignores: `core.excludesFile`, or its default.
fn excludes_file() -> Option<PathBuf> {
    // Run from / so that no repository's own config applies.
    let configured = Command::new("git")
        .args(["-C", "/", "config", "--type=path", "core.excludesfile"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
        .filter(|path| !path.is_empty());
    if let Some(path) = configured {
        return Some(path.into());
    }
    let config = env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(env::home_dir()?.join(".config")))?;
    Some(config.join("git/ignore"))
}

fn ignores_todos(file: &Path) -> bool {
    let mut builder = GitignoreBuilder::new("");
    // A missing file or a bad line leaves the other patterns in place.
    let _ = builder.add(file);
    builder
        .build()
        .is_ok_and(|rules| rules.matched(FILE_NAME, false).is_ignore())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_patterns_as_git_does() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ignore");
        for (patterns, ignored) in [
            ("# todos\n.todo.md\n", true),
            ("*.todo.md\n", true),
            ("# .todo.md\n", false),
            (".todo.md\n!.todo.md\n", false),
            ("", false),
        ] {
            std::fs::write(&file, patterns).unwrap();
            assert_eq!(ignores_todos(&file), ignored, "{patterns:?}");
        }
        assert!(!ignores_todos(&dir.path().join("missing")));
    }
}
