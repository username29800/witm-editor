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

## Syntax highlighting

In navigation mode the document is coloured according to its file name. Built-in definitions cover
Rust, C/C++, Python, JSON, TOML, XML/HTML and Markdown. They are plain XML files in
[`witmed-core/syntax/`](witmed-core/syntax/), compiled into the program, and double as examples.

### Adding a language

Write a definition file, then register it from the directory you will start witmed in:

```powershell
witmed --register-syntax syntax/lua.xml
```

```powershell
witmed --list-syntax
```

```powershell
witmed --unregister-syntax syntax/lua.xml
```

`--register-syntax` checks the file first and refuses one that doesn't parse. It records the path in
`wmed_syntaxref.xml` in the **current directory**, creating that file if needed. At start-up witmed reads
`wmed_syntaxref.xml` from the directory it was started in and loads every listed file.
Relative paths are resolved against that directory. A registered definition wins over a built-in one for
the same extension. A listed file that is missing or broken doesn't stop start-up; the status line reports
it, and `--list-syntax` shows `OK` or the error for every entry.

```xml
<?xml version="1.0" encoding="UTF-8"?>
<syntax-references>
  <syntax path="syntax/lua.xml"/>
</syntax-references>
```

### Definition format

```xml
<?xml version="1.0" encoding="UTF-8"?>
<syntax name="Lua" extensions="lua" filenames="" word-chars="">
  <style class="keyword" color="lightmagenta" bold="true"/>
  <region class="comment" start="--[[" end="]]" multiline="true"/>
  <region class="comment" start="--"/>
  <region class="string" start="&quot;" end="&quot;" escape="\"/>
  <keywords class="keyword">local function end if then else return</keywords>
  <pattern class="number" regex="\b[0-9]+(\.[0-9]+)?\b"/>
</syntax>
```

| Element / attribute | Meaning |
|---|---|
| `<syntax name extensions filenames word-chars>` | `extensions` and `filenames` are lists separated by spaces or commas, matched case-insensitively. `word-chars` adds characters to letters, digits and `_` when deciding word boundaries |
| `<region class start end escape multiline>` | Text from `start` to `end`. Without `end` it runs to the end of the line. `escape` skips the next character. `multiline="true"` lets an unclosed region continue on the next lines |
| `<keywords class ignore-case>` | Whole words, separated by whitespace |
| `<pattern class regex>` | A regular expression ([Rust `regex` syntax](https://docs.rs/regex/latest/regex/#syntax), no look-around). `^` means the start of the line |
| `<style class color bold>` | Colour for a class: `#rrggbb` or `black red green yellow blue magenta cyan gray darkgray lightred lightgreen lightyellow lightblue lightmagenta lightcyan white` |

At each position the rules are tried in file order, and the first match wins. Rules never start inside a
word. These class names have default colours: `keyword type string comment number constant function
link tag attribute macro preproc property heading emphasis`. Any other class name needs a `<style>` to
be visible. Remember to escape `&`, `<` and `"` in attributes as `&amp;`, `&lt;` and `&quot;`.

## Layout

| Crate | Role |
|---|---|
| `witmed-core` | Buffer, branchless diff stack (undo/redo), mode state machine, chained search, completion, snippets, UI language, XML syntax definitions and highlighter. No terminal or file-system code (builds for `wasm32-unknown-unknown`) |
| `witmed-tui` | crossterm + ratatui terminal frontend: key mapping, button bar (mouse), colours, atomic file saves, JSON snippet store, `wmed_syntaxref.xml`, command-line options |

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
| Where highlighting shows | Navigation mode, including while a window opened from it is on screen. Delete and duplicate modes show plain text so their marks stand out |
| Choosing a syntax | By file name, then extension; chosen again when the path changes (open, new, save as). Files with no match stay plain |
| Registering syntaxes | Through command-line options (the spec has no key for it). The reference file is only created when something is registered |

## Known limits

- The buffer is a plain list of lines; very large files need a rope.
- Completion re-scans every word in the document on each keystroke.
- Only UTF-8 files open.
- OS error texts (for example "file not found" from the system) come in the OS's own language.
  Errors in syntax definitions (with their line numbers) are always in English.
- Highlighting rescans from the top of the file after each edit, up to the last visible line.
- Rules see one line at a time; only `multiline` regions carry over to the next line.
