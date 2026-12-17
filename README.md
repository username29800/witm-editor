# witmed — windowed-input text mode editor (prototype)

A Rust prototype of a modal line editor built around windowed editing.
It runs in terminals on Windows and Unix-like systems (Linux, macOS, POSIX).

## Build and run

```powershell
cargo run --release -p witmed-tui -- file.txt
```

```powershell
cargo test --workspace
```

- Open / new file / quit: `O` / `N` / `Q` (shift-o/n/q), in navigation mode and in the window waiting state. `Ctrl-Q` also quits.
  With unsaved changes, press the same key a second time to go ahead.
- Save: `S` (shift-s) in the window waiting state.

## Language

The UI is in English by default. Korean is also available:

```powershell
cargo run --release -p witmed-tui -- --lang ko file.txt
```

`--lang en|ko` picks the language for one run. The `WITMED_LANG` environment variable (`en` or `ko`, locale forms like `ko_KR.UTF-8` also work) sets it for every run; `--lang` wins over it.

## Layout

| Crate | Role |
|---|---|
| `witmed-core` | Buffer, branchless diff stack (undo/redo), mode state machine, chained search, completion, snippets, UI language. No terminal or file-system code (builds for `wasm32-unknown-unknown`) |
| `witmed-tui` | crossterm + ratatui terminal frontend: key mapping, button bar (mouse), atomic file saves, JSON snippet store, `--lang` option |

File I/O and snippet storage sit behind the `Storage` trait, so a GUI or web frontend can reuse the same core later.

## Keys

| State | Keys |
|---|---|
| Navigate | `hjkl0-`/arrows move, `w` window, `d` delete mode, `m` duplicate mode, `e` toggle wrap, `r` repeat last move, `u`/`U` undo/redo, `O` open, `N` new file, `Q` quit |
| Window input | free typing, `Ctrl-p/n/f/b/a/e`, `.` + Enter on an empty line → waiting, Enter/Tab pick a suggestion, Backspace accepts it, mod-Enter forces a newline |
| Window waiting | `i a f r b d s l p e c`, `D` (snippet menu), `S` (save), `Q`/`N`/`O` (quit, new file, open) |
| Chained search | `f` next, `F`/Esc back to the window, `hjkl0-` |
| Delete mode | `x`/`d` mark, Enter delete, `q` cancel |
| Duplicate mode | `r` toggle cursor marker, `s`/`d` range, `w` window, `q` leave |

Which key combination arrives as mod-Enter depends on the terminal:
Shift/Ctrl+Enter on Windows, Alt+Enter or Ctrl+J in ordinary Unix terminals. The bar's `mod-enter` button works everywhere.

## Decisions for points the spec leaves open

| Point | Decision |
|---|---|
| Escape pattern vs. completion | If the line equals the escape pattern and no suggestion is selected yet, Enter leaves input |
| Undo step | One window session (from `w` to `i`/`a`/`d`), or one Enter in delete mode |
| Default window | 40×8, escape pattern `.` |
| Length unit (`b`'s K, cursor) | Grapheme clusters |
| Cursor after an edit | `i`: end of the inserted text; `a`: end of the appended text (kept within the line); line deletion: same line number |
| Where `r` / `b` put text | `r` adds a new window line; `b` appends to the window's last line |
| "Empty line" for `d` | The cursor line is empty when `d` is pressed |
| What `r` repeats | The last `hjkl0-`/arrow move from any mode; stops early when the cursor can't move further |
| Chained search | Whole-word match, starting just after the cursor, no wrap-around |
| Duplicate-mode targets sharing a line | One edit per position; line commands (`a`, `r`, line deletion) once per line; overlapping `b` ranges merged |
| `f` in a duplicate-mode window | Disabled (the cursor doesn't affect markers) |
| Markers and insertion | Markers stay left of inserted text (so range markers stay at line start) |
| Esc while typing in a window | Closes the suggestion list if open, otherwise goes to waiting without deleting a line |
| Shift toggle | Applies to the next input, whether a bar click or a key press |
| Text-field mode | Shown disabled in the terminal |
| Tabs | Shown 4 columns wide |
| Quit / new / open with unsaved changes | The same key must be pressed again right away (any other key cancels) |
| `q`/`n`/`o` buttons in the waiting bar | Only the shifted forms are bound there, so the buttons send `Q`/`N`/`O` directly. Plain `q`/`n`/`o` keys do nothing there, so you can't quit by accident |
| Open file | The prompt is pre-filled with the current file's folder. A missing file is not opened; an error is shown (for a new file, use `N` then `S`) |
| New file (`N`) / open (`O`) | Cursor, undo history, markers and window are reset; the session's completion words are kept |
| `Ctrl-Q` | Same as `Q` (kept as a shortcut) |
| Language | English by default; Korean via `--lang ko` or `WITMED_LANG=ko`. No in-editor switch key (the spec has none) |

## Known limits

- The buffer is a plain list of lines; very large files need a rope.
- Completion re-scans every word in the document on each keystroke.
- Only UTF-8 files open.
- OS error texts (for example "file not found" from the system) come in the OS's own language.
