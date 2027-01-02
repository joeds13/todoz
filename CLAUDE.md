# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

todoz is a ratatui terminal editor for the `.todo.md` files below `~/Git` (or `TODOZ_ROOT`, or a path argument), plus an optional global `~/.todo.md`. The README has the user-facing behaviour and keys.

## Commands

Tools and tasks come from `mise.toml`:

```sh
mise run dev         # run from source, on made-up todos
mise run dev:live    # run from source, on the real ones
mise run check       # all pre-commit hooks: gitleaks, actionlint, fmt, clippy (-D warnings), tests
mise run audit       # cargo deny: advisories and licences (CI runs this too, pre-commit doesn't)
mise run changelog   # preview the next release's notes
cargo test --locked vim_operators   # one test, by name
```

`prek run --all-files` only sees files git knows about, so `git add` new ones first.

**Running the app edits real files.** Opening a file, including by moving through the sidebar or just starting up, removes its blank lines on disk. So try a build with `mise run dev`, never `dev:live`. It changes `HOME` too, because of the global list. Add cases to `dev/run-with-made-up-todos`.

## Architecture

`main.rs` loops: send `app.escapes`, draw, handle every waiting event, and `tick` once a second.

- **`doc.rs`**: one file's lines, cursor, undo history and disk state. All text editing is here, with no knowledge of modes or keys.
- **`app.rs`**: modes, focus, and turning keys and mouse events into `Doc` calls.
- **`ui.rs`**: wraps lines into `Row`s and draws them. It writes the areas, rows and scroll position back to `app.view`, which mouse handling uses to work out what was clicked.
- **`picker.rs`**: the dialog for creating a file: its list of folders and fuzzy search. While `app.picker` is set, it gets all keys, pastes and mouse events.
- **`width.rs`**: how many columns text takes, and wrapping and drawing by that.
- **`term.rs`**: setup, restore and escape sequences (OSC 7, 22 and 52, the Kitty keyboard protocol). `App` never writes to the terminal: it appends to `app.escapes`, which tests can inspect.
- **`tests.rs`**: drives the whole app with keys against temporary files and a `TestBackend`. `check(before, keys, after)` covers most editing behaviour, and a seeded random-key test looks for panics.

## Invariants

- The file format is only lines and indented lines. Bullets and boxes are drawn, never written. A file's own indentation, line endings and symlink are kept.
- Saving must never overwrite someone else's edit. `App::handle` calls `sync_current` before applying a key, then saves after it. If the cursor's line has gone, the key is dropped, so that half a `dd` can't delete another todo.
- Cutting and copying whole lines takes their sub-items too (`Doc::with_sub_items`), and pasting never lands between a todo and its sub-items (`Doc::put_row`). `cc`, `>>` and `<<` only affect the lines themselves.
- Blank lines are left out on reading and writing. An empty line exists only in memory, while it's being typed. Ones added by another program are hidden but not rewritten until the next edit.
- `Pos.col` is a byte offset into `Line::text` (after the indentation) and always on a grapheme boundary. Move with `doc::prev`, `doc::next` and `doc::snap`, not arithmetic.
- Terminals disagree about the width of emoji and other combined characters, so `main.rs` asks the terminal (`term::measure`) and `app.widths` remembers. Measure and draw todo text and repo names through `Widths`, never `unicode-width` or a ratatui `Span`, and keep working if the terminal never answers.
- Call `App::edit` (or `Doc::checkpoint`) before a change: that makes the undo step.
- Drawing must cope with any window size, including 1x1.

## Commits

- Commit each logical change on its own as soon as it's finished and `mise run check` passes, without waiting to be asked. Keep its tests and docs in the same commit, and don't leave finished work uncommitted or mix unrelated changes.
- **Always ask before releasing.** The user decides when to group commits into a release, so never run `mise run bump`, start the Bump workflow or push a tag without a yes for that release.
- Use conventional commits (`feat:`, `fix:`, `docs:`). Each subject becomes a line in the release notes, so write it for someone using todoz.

## Releases

`mise run bump` runs `annover bump --no-release` from a clean, pushed `main`. `bump.yml`, started by hand, runs it on GitHub and then starts `release.yml`, because a tag pushed by a workflow triggers nothing. The tag triggers `release.yml`, which builds each target on its own runner and creates the GitHub release with git-cliff notes. The release is created there, not by annover, so that mise never sees one without downloads.

- Versions are `<year>.<n>`, stored as `<year>.<n>.0` in `Cargo.toml`; `ui::VERSION` drops the `.0`.
- CI skips commits starting `chore: bump version to`, because the release workflow tests those.

<!-- homelab:start. Copied from docs/app-repo-pointer.md in joeds13/turingpi_talos_cluster: edit it there -->

## Maintainer's guidance

This repo is public: never add details of anyone's own deployment, or a secret.

If you work for the maintainer, read `docs/app-repo-pointer.md` in `joeds13/turingpi_talos_cluster`
and follow the block for private repos. Everyone else can ignore this section.

<!-- homelab:end -->
