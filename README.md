# todoz

A small terminal editor for the `.todo.md` files in your repos. Repos are listed on the left and the chosen one's todos are on the right. Every change is saved straight away.

The files stay as plain as they look: a todo per line, with details on indented lines below it. The boxes and bullets are only on screen.

```
buy milk
	oat, not almond
fix the gate
```

## Install

```sh
mise use -g github:joeds13/todoz   # install
mise upgrade github:joeds13/todoz  # update
```

There are builds for Apple Silicon Macs and arm64 Linux.

## Use

Run `todoz`. It searches `~/Git`, or the folder in `TODOZ_ROOT`, or the one you give it: `todoz ~/Work`. Hidden folders and dependency folders such as `node_modules` are skipped. If you run it inside a repo with a todo file, it opens that one.

To add a repo to the list, press `N`, type part of its name and press `Enter`. That creates an empty `.todo.md` there, ready for the first todo. If you have a `~/.todo.md`, it is listed first as `global`, and `~` opens it from anywhere.

| Keys | |
|---|---|
| `Tab`, `Ctrl-h`, `Ctrl-l` | switch between the list and the todos |
| `~` | open the global list |
| `N` | create a `.todo.md` in a folder you search for |
| `h` `j` `k` `l` `w` `b` `e` `0` `$` `gg` `G` `Ctrl-d` `Ctrl-u` | move |
| `i` `a` `I` `A` `o` `O` | type; `Tab` and `Shift-Tab` indent while typing |
| `>>` `<<` | indent, outdent |
| `dd` `yy` | cut, copy a todo and its sub-items |
| `p` `P` | paste below, above |
| `cc` | change a line |
| `d` `y` `c` with a motion, `x` `D` `C` | the same for part of a line |
| `V` | select lines |
| `u` `Ctrl-r` | undo, redo |
| `?` | help |
| `q`, `:q` | quit |

In the list, `o` starts a new todo at the end of the chosen file. Most keys take a count, such as `3dd`. With the mouse you can click a repo or a todo, drag to select lines, and scroll.

- **Sub-items:** these go with their todo when you cut or copy it. A sub-item can also be cut or copied by itself, and pasting never splits a todo from its sub-items.
- **Moving todos between files:** cut with `dd`, or select with `V` or the mouse and press `d`. Then choose another repo and press `p`: from the list it adds to the end of the file, and in the todos it pastes below the cursor. Sub-items take on that file's indentation.
- **Other editors:** changes made elsewhere show up within a second. If one replaces something you wanted, `u` brings it back.
- **Blank lines:** these are removed from a file when you open it. Any added elsewhere after that are hidden, and go the next time you change something.
- **Git:** you're warned if your global git ignore doesn't cover `.todo.md`.
- **Indentation:** new sub-items use a tab, or spaces if the file already does.

### In Ghostty

It works in any modern terminal, but in Ghostty:

- new splits and tabs open in the chosen repo's folder
- copying with `y` goes to the system clipboard, over SSH too
- `Esc` acts at once, and drawing doesn't flicker
- the mouse pointer and cursor change shape with what you're doing
- colours follow your theme

Hold `Shift` while dragging to select text as you normally would.

## Development

```sh
mise install
mise run setup   # install the pre-commit hooks
mise run dev     # run from source, on made-up todos
mise run dev:live   # run from source, on your real ones
mise run check   # format, lint and test
mise run bump    # release the next version
```

`bump` uses [annover](https://github.com/joeds13/annover) to set the version, tag it and push. The [Bump workflow](https://github.com/joeds13/todoz/actions/workflows/bump.yml) runs it on GitHub instead. The tag makes GitHub Actions build the downloads and create a release, with a changelog from the commit messages. Write those as [conventional commits](https://www.conventionalcommits.org).
