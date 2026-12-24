# witmed — windowed-input text mode editor

A line editor built around **window-mode editing**: text is typed into a small
inline window and then placed into the document with one-shot commands.
witmed has a full text-mode interface, vi-style navigation (`hjkl0-`), its own
modal editing, and syntax highlighting that can be extended with XML rule files.

Targets Windows and Unix-like systems (Linux, macOS, other POSIX systems).

## Build and run

```sh
cargo build --release
./target/release/witmed [--lang en|ko] [FILE]
```

| Option | Meaning |
|---|---|
| `--lang en\|ko` | UI language (English by default; `WITMED_LANG` works too) |
| `--register-syntax FILE` | Check a syntax rule file and add it to `wmed_syntaxref.xml` |
| `--unregister-syntax FILE` | Remove it from `wmed_syntaxref.xml` |
| `--list-syntax` | List built-in and registered syntaxes |
| `--help` | Usage |

A `FILE` that does not exist opens as an empty buffer bound to that path.

## Layout

```
 ⇄F6  ◀F7  w:window e:wrap r:repeat move …                1/2 F8▶  ⇄F6     ← button bar
  1 fn main() {
  2     let x = 1;                 ← cursor line (window anchor)
    typed text                     ← window rows (shaded, full line width)
    lines 1  chars 10  row 1 col 11         ← window status row
  3 }                              ← covered lines move down
 NAVIGATE │ src/main.rs [+]    message …                  Rust  2:9          ← status line
```

* **Button bar** — always visible and lists *every* key usable in the current
  state as `key:function`. Buttons at both ends scroll pages (`F7`/`F8`) and
  move the bar (`F6`), cycling top → bottom → right → left. Items can be clicked.
* **Inline window** — opens on the line after the cursor with one input row and
  a status row; each newline adds a row and the window never shrinks. It spans
  the whole line area, whatever the cursor column; its top-left corner sits at
  the start of the line under the cursor line. Near the bottom of the screen the
  window opens above the cursor line instead.
* **Status line** — mode, file, unsaved mark, messages, syntax name, position.

## Modes and keys

### Navigation mode (default)

| Key | Action |
|---|---|
| `h j k l` / arrows | left, down, up, right |
| `0` / `-` | first / last character of the line |
| `w` | open a window at the cursor |
| `e` | toggle line wrapping (also applies inside the window: long window lines wrap and the window grows to fit them) |
| `r` | repeat the last movement N times (asks for N) |
| `d` / `m` | delete mode / duplicate mode |
| `u` / `U` | undo / redo |
| `O` / `N` / `Q` | open a file (asks for a path) / new scratch buffer / quit |

With unsaved changes, `O`, `N` and `Q` must be pressed twice in a row.

**Paths** are typed Unix-style: `/` separates directories, `~` is the home
directory, `.` and `..` work as usual, and on Windows `/c/...` means drive `C:`
(as in Git Bash; `C:\...` also works). In the open-file prompt `Tab` completes
the path before the cursor: a single match is filled in (a directory gets a
trailing `/`), several matches are filled to their common prefix and listed
after the input. Hidden entries are offered when the name starts with `.`;
case is ignored only when nothing matches exactly.

### Window mode — typing

Anything typed goes into the window. `Ctrl-p/n/f/b` move to the previous row,
next row, next column, previous column; `Ctrl-a`/`Ctrl-e` go to the start/end
of the row. `Tab`, `Backspace`, arrows and `Esc` (stop typing) work as usual.

A row that equals the **escape pattern** (default `.`, as in ed) followed by a
newline is removed and the window goes to the waiting state.

**Completion**: `Enter` after a partial word opens a list of words typed in this
session (newest first) and words within 1 kB before and after the cursor
(nearest first). In the list: `e`/`p` previous, `f`/`k` next, `l` insert,
`Backspace` leave, `Enter` leave and insert a newline.
`Shift-Enter` or `Ctrl/Alt/Super-Enter` (also `Ctrl-J`) inserts a newline without completion.

### Window mode — waiting

| Key | Action |
|---|---|
| `i` | insert the window text at the cursor → navigation mode |
| `a` | append it to the end of the cursor line → navigation mode |
| `d` | discard the window; on an empty line the line itself is deleted → navigation mode |
| `f` | keyword chain search (see below) |
| `r` | move the cursor line into the window (the line becomes empty) |
| `b` | move K characters from the cursor into the window (asks for K) |
| `s` / `l` / `p` | save as snippet / replace with a snippet / append a snippet |
| `D` | snippet menu: browse and delete |
| `e` | type into the window again |
| `c` | window settings: starting rows and escape pattern |
| `S` | save the file |
| `q` / `n` / `o` | quit / new buffer / open a file |
| `shift` | one-shot shift button: the next key is upper-case |

Deleting text is done by taking it into a window (`r`, `b`) and discarding the window.

**Chain search (`f`)** hides the window and finds the window's first word after the
cursor. Pressing `f` again extends the match to the next document word if it equals the
next window word; otherwise it looks for the first word again after the last match.
The cursor follows the matches and the search does not wrap around. `hjkl0-` move
freely; `Esc` or `F` shows the window again at the cursor.

**Saving (`S`)** asks for a file name, pre-filled with the open file's name. The same
name saves in place; another name asks for a directory and saves there as a new file
(an existing file needs a second `Enter` to be overwritten).

### Delete mode

`x`/`d` mark or unmark the cursor line, `Enter` deletes the marked lines (one undo
step), `q` goes back. `hjkl0-` move.

### Duplicate mode

`r` toggles a cursor marker at the cursor; `s` and `d` place the src and dst
markers, and every line in the src–dst range gets a marker at its start (moving
either end redraws them; there is one src–dst pair). The cursor only places
markers. `w` opens a window whose result goes to **every marker**. In that window
`r` takes the line of every marker and `b` takes K characters at every marker,
in line order, one window line each. If the window still has one line per marker
when it closes, line *i* goes back to marker *i*, so each line can be edited on
its own; if the line count changed, every marker gets the whole window text.
Finishing the window returns to duplicate mode; `q` returns to navigation mode.
Delete mode cannot be entered from here, and without markers no window opens.

## Syntax highlighting

Built-in rule files (`witmed-core/syntax/*.xml`, compiled into the binary):

| Family | Languages |
|---|---|
| C-like | C, C++, C#, Objective-C |
| JVM | Java, Kotlin |
| System | Rust, Zig |
| Service | JavaScript, TypeScript, Perl, Go |
| Script | Shell (sh, bash, zsh), Python |
| Markup | XML, HTML, Markdown |

A syntax is chosen by file name, then extension, then the `#!` line.

### Adding a language

```sh
witmed --register-syntax syntax/lua.xml
```

checks the file and records it in `wmed_syntaxref.xml` in the current directory;
witmed reads that file at start-up and reports broken entries on the status line.
Registered syntaxes win over built-in ones with the same extension.

```xml
<syntax name="Lua" extensions="lua" filenames="" shebang="lua">
  <style class="keyword" color="magenta" bold="true"/>
  <region class="comment" start="--[[" end="]]" multiline="true"/>
  <region class="comment" start="--" end="$"/>
  <region class="string" start="&quot;" end="&quot;" escape="\"/>
  <keywords class="keyword">and break do else end for function if local</keywords>
  <pattern class="number" regex="[0-9][0-9a-zA-Z_.]*"/>
</syntax>
```

* `region` — from `start` to `end` (`$` = end of line); `escape` skips the next
  character; `multiline="true"` lets it continue on the following lines.
* `keywords` — whole words; `ignore-case="true"` is optional.
* `pattern` — a regular expression (Rust `regex` syntax) that must match at the position.
* `style` — colour (`black red green yellow blue magenta cyan gray darkgray white`,
  the `light…` variants, or `#rrggbb`) and `bold`/`italic`/`underline` for a class.
  Classes without a style use defaults for `comment string keyword type number
  constant preproc function builtin tag attribute variable heading emphasis link code`.

Rules are tried in file order at each position; the first match wins.

## Design decisions

Points the specification leaves open, and how this implementation settles them:

| Topic | Decision |
|---|---|
| Words | Letters and digits of any script (ASCII `A-Z a-z 0-9` included) and `_`; whitespace and punctuation separate words. |
| Columns | Grapheme clusters, so Hangul or emoji count as one column. |
| Cursor | Sits on a character; `i` inserts before it, `b` takes K characters starting with it. |
| `r` (take line) | Adds the line as a new window row when the window already has text. |
| Escape | Checked on `Enter` and on modified Enter; `Esc` also stops typing without removing a row. |
| Undo | Branchless stack of diffs. A whole window session (from `w` to `i`/`a`/`d`) is one step, as is one delete-mode `Enter`. |
| Duplicate markers | Only src or only dst marks that one line. Markers follow edits and stay until `q`. |
| `q n o` in waiting | Same as `Q N O` in navigation mode, guarded when the window has text. |
| Window width | The window spans the whole line area (from the left edge of the text to the right edge), whatever the cursor column. It opens below the anchor line, or above it when there is no room below. A window taller than the screen scrolls inside. |
| Highlighting | Applied to document text in every mode; window text is plain. |
| Tabs | Shown as four cells. |
| Snippets | Stored as JSON in the platform data directory (`…/witmed/snippets.json`). |

## Not applicable to the terminal frontend

* **Text-field input mode** needs a GUI or web frontend. The input-mode button
  (`F2`) is shown, and pressing it explains that only key-code mode is available.
* **Cursor geometry from a hidden 320-character string** (re-measured on resize
  and after 400 ms) applies to GUI rendering only.

`witmed-core` has no terminal or file-system code and builds for
`wasm32-unknown-unknown`, so a GUI or web frontend can reuse it.

## Project layout

```
witmed-core/   document, diff undo stack, modal state machine, completion, syntax engine
  syntax/      built-in XML rule files
  tests/       flow tests driving the editor key by key
witmed-tui/    terminal frontend (ratatui/crossterm): rendering, keys, files, syntax registration
```

## Known limits

* Mouse support is limited to the button bar.
* Shift-Enter is detected on Windows and in terminals with the kitty keyboard
  protocol; elsewhere use Ctrl-J or Alt-Enter.
* Highlighting is line-based; constructs that depend on wider context (heredocs,
  nested template strings, Perl regex literals) are approximated.
