//! The modal state machine. Frontends feed [`Key`]s to [`Editor::handle`]
//! and draw what the public fields and accessors describe.

use std::collections::BTreeSet;
use std::path::Path;

use crate::complete::Completer;
use crate::doc::{advance, Document, Edit, History, Pos, Step};
use crate::i18n::Lang;
use crate::storage::{Snippets, Storage};
use crate::text::{gbyte, glen, gslice, word_prefix, word_spans, words};

/// Input the editor understands. Frontends translate their own events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Enter,
    /// Shift/Ctrl/Alt/Super + Enter: a newline that skips completion.
    ForceNewline,
    Backspace,
    Delete,
    Esc,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    /// The one-shot shift button of the waiting-state bar.
    ShiftToggle,
    /// Key-code / text-field input switch (text fields need a GUI or web frontend).
    InputModeToggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Navigate,
    Delete,
    Duplicate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Typing into the window.
    Active,
    /// Window shown, one-shot commands accepted.
    Waiting,
    /// Keyword chain search: window hidden, hjkl0- navigation.
    Searching,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Down,
    Up,
    Right,
    First,
    Last,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub items: Vec<String>,
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    /// Matched document words, first to last.
    pub hits: Vec<(Pos, Pos)>,
    /// Index of the last matched window word.
    pub word: usize,
    /// Cursor position after the last step; moving the cursor restarts the chain.
    at: Pos,
}

#[derive(Clone, Debug)]
pub struct Window {
    /// Document position the window hangs from (its top-left corner).
    pub anchor: Pos,
    pub lines: Vec<String>,
    /// Cursor inside the window (line, grapheme column).
    pub cur: Pos,
    pub phase: Phase,
    /// Content rows shown; grows with newlines and never shrinks.
    pub rows: usize,
    /// Opened from duplicate mode: changes go to every marker.
    pub from_duplicate: bool,
    pub completion: Option<Completion>,
    pub chain: Option<Chain>,
    /// Duplicate origin: what `r` / `b` took, one window line per target.
    taken: Option<Taken>,
}

/// What `r` / `b` took from the markers of a duplicate-mode window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taken {
    /// Whole lines, one per marker line.
    Lines,
    /// Characters, one run per marker.
    Chars,
}

impl Window {
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    pub fn char_count(&self) -> usize {
        self.lines.iter().map(|l| glen(l)).sum()
    }

    fn grow(&mut self) {
        self.rows = self.rows.max(self.lines.len());
    }

    fn set_text(&mut self, t: &str) {
        self.lines = t.split('\n').map(str::to_string).collect();
        let last = self.lines.len() - 1;
        self.cur = Pos::new(last, glen(&self.lines[last]));
        self.grow();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKind {
    RepeatCount,
    OpenPath,
    TakeCount,
    SnippetName,
    WindowSize,
    EscapePattern,
    SaveName,
    SaveDir(String),
}

#[derive(Clone, Debug)]
pub struct Prompt {
    pub kind: PromptKind,
    pub label: String,
    pub input: String,
    /// Cursor in `input`, in graphemes.
    pub cur: usize,
    /// Extra text shown after the input, such as path completion choices.
    pub hint: String,
    confirm: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickKind {
    Replace,
    Append,
}

/// Choosing a snippet for `l` / `p`.
#[derive(Clone, Debug)]
pub struct Picker {
    pub kind: PickKind,
    pub filter: String,
    pub index: usize,
}

/// The `D` snippet menu: browse and delete.
#[derive(Clone, Debug)]
pub struct SnippetMenu {
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Content rows a new window starts with.
    pub min_rows: usize,
    /// A window line equal to this, followed by a newline, ends typing.
    pub escape: String,
}

impl Default for Config {
    fn default() -> Self {
        Config { min_rows: 1, escape: ".".into() }
    }
}

/// One entry of the button bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarItem {
    pub key: String,
    pub desc: String,
    /// What pressing the button sends; `None` for labels that cannot be pressed.
    pub send: Option<Key>,
}

/// Adds one bar item: key label, English and Korean description, key sent.
type AddItem<'a> = dyn FnMut(&str, &str, &str, Option<Key>) + 'a;

#[derive(Clone, Copy)]
enum Finish {
    Insert,
    Append,
    Discard,
}

pub struct Editor {
    pub lang: Lang,
    doc: Document,
    path: Option<String>,
    dirty: bool,
    version: u64,
    pub cursor: Pos,
    want_col: usize,
    pub mode: Mode,
    pub window: Option<Window>,
    pub prompt: Option<Prompt>,
    pub picker: Option<Picker>,
    pub menu: Option<SnippetMenu>,
    /// Lines marked in delete mode.
    pub delete_marks: BTreeSet<usize>,
    /// Cursor markers of duplicate mode.
    pub cursor_markers: Vec<Pos>,
    pub src: Option<usize>,
    pub dst: Option<usize>,
    pub wrap: bool,
    pub config: Config,
    pub message: Option<String>,
    pub quit: bool,
    history: History,
    tx: Option<Step>,
    last_move: Option<Move>,
    completer: Completer,
    snippets: Snippets,
    shift: bool,
    guard: Option<Key>,
    armed: Option<Key>,
    storage: Box<dyn Storage>,
}

fn move_of(key: Key) -> Option<Move> {
    Some(match key {
        Key::Char('h') | Key::Left => Move::Left,
        Key::Char('j') | Key::Down => Move::Down,
        Key::Char('k') | Key::Up => Move::Up,
        Key::Char('l') | Key::Right => Move::Right,
        Key::Char('0') | Key::Home => Move::First,
        Key::Char('-') | Key::End => Move::Last,
        _ => return None,
    })
}

/// Longest common prefix, compared without case; the text comes from the
/// first name.
fn common_prefix<'a>(mut names: impl Iterator<Item = &'a str>) -> String {
    let Some(first) = names.next() else { return String::new() };
    let mut n = first.chars().count();
    for name in names {
        n = first
            .chars()
            .zip(name.chars())
            .take(n)
            .take_while(|(a, b)| a == b || a.to_lowercase().eq(b.to_lowercase()))
            .count();
    }
    first.chars().take(n).collect()
}

fn insert_at(s: &mut String, col: usize, t: &str) {
    let b = gbyte(s, col);
    s.insert_str(b, t);
}

fn remove_at(s: &mut String, col: usize) {
    let a = gbyte(s, col);
    let b = gbyte(s, col + 1);
    s.replace_range(a..b, "");
}

impl Editor {
    pub fn new(mut storage: Box<dyn Storage>, lang: Lang) -> Self {
        let snippets = storage.load_snippets();
        Editor {
            lang,
            doc: Document::new(),
            path: None,
            dirty: false,
            version: 0,
            cursor: Pos::default(),
            want_col: 0,
            mode: Mode::Navigate,
            window: None,
            prompt: None,
            picker: None,
            menu: None,
            delete_marks: BTreeSet::new(),
            cursor_markers: Vec::new(),
            src: None,
            dst: None,
            wrap: false,
            config: Config::default(),
            message: None,
            quit: false,
            history: History::default(),
            tx: None,
            last_move: None,
            completer: Completer::default(),
            snippets,
            shift: false,
            guard: None,
            armed: None,
            storage,
        }
    }

    fn t(&self, en: &str, ko: &str) -> String {
        self.lang.pick(en, ko).to_string()
    }

    fn say(&mut self, en: &str, ko: &str) {
        self.message = Some(self.t(en, ko));
    }

    // ----- read access for frontends -----

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    /// Changes whenever the text changes.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub fn file_name(&self) -> Option<String> {
        let p = self.path.as_deref()?;
        Path::new(p).file_name().map(|f| f.to_string_lossy().into_owned())
    }

    pub fn snippets(&self) -> &Snippets {
        &self.snippets
    }

    pub fn shift_latched(&self) -> bool {
        self.shift
    }

    pub fn completer(&self) -> &Completer {
        &self.completer
    }

    /// Duplicate-mode markers: cursor markers plus the start of every line
    /// in the src–dst range, sorted.
    pub fn markers(&self) -> Vec<Pos> {
        let mut v = self.cursor_markers.clone();
        let last = self.doc.line_count() - 1;
        match (self.src, self.dst) {
            (Some(a), Some(b)) => v.extend((a.min(b)..=a.max(b).min(last)).map(|l| Pos::new(l, 0))),
            (Some(a), None) | (None, Some(a)) => v.push(Pos::new(a.min(last), 0)),
            (None, None) => {}
        }
        v.sort();
        v.dedup();
        v
    }

    /// Words matched by the chain search.
    pub fn search_hits(&self) -> &[(Pos, Pos)] {
        match self.window.as_ref().and_then(|w| w.chain.as_ref()) {
            Some(c) => &c.hits,
            None => &[],
        }
    }

    /// Picker entries after filtering.
    pub fn picker_names(&self) -> Vec<String> {
        let Some(p) = &self.picker else { return Vec::new() };
        let f = p.filter.to_lowercase();
        self.snippets.keys().filter(|k| k.to_lowercase().contains(&f)).cloned().collect()
    }

    pub fn window_status(&self) -> String {
        let Some(w) = &self.window else { return String::new() };
        match self.lang {
            Lang::En => format!(
                "lines {}  chars {}  row {} col {}",
                w.lines.len(),
                w.char_count(),
                w.cur.line + 1,
                w.cur.col + 1
            ),
            Lang::Ko => format!(
                "줄 {}  글자 {}  행 {} 열 {}",
                w.lines.len(),
                w.char_count(),
                w.cur.line + 1,
                w.cur.col + 1
            ),
        }
    }

    pub fn mode_label(&self) -> String {
        if let Some(w) = &self.window {
            let s = match w.phase {
                Phase::Active => self.t("WINDOW", "창"),
                Phase::Waiting => self.t("WINDOW (waiting)", "창 (대기)"),
                Phase::Searching => self.t("WINDOW (search)", "창 (연쇄 검색)"),
            };
            return if w.from_duplicate { format!("{s} {}", self.t("[dup]", "[복제]")) } else { s };
        }
        match self.mode {
            Mode::Navigate => self.t("NAVIGATE", "탐색"),
            Mode::Delete => self.t("DELETE", "삭제"),
            Mode::Duplicate => self.t("DUPLICATE", "복제"),
        }
    }

    // ----- files -----

    /// Opens `path`; a missing file starts an empty buffer bound to it.
    pub fn open(&mut self, path: &str) {
        match self.storage.read_file(path) {
            Ok(Some(text)) => {
                self.load_document(Document::from_text(&text), Some(path.to_string()));
                self.message = Some(format!("{} {path}", self.t("Opened", "열었습니다:")));
            }
            Ok(None) => {
                self.load_document(Document::new(), Some(path.to_string()));
                self.message = Some(format!("{} {path}", self.t("New file:", "새 파일:")));
            }
            Err(e) => self.message = Some(format!("{}: {e}", self.t("Cannot open", "열 수 없습니다"))),
        }
    }

    fn load_document(&mut self, doc: Document, path: Option<String>) {
        if let Some(w) = self.window.take() {
            self.completer.learn(&w.text());
        }
        self.end_tx();
        self.doc = doc;
        self.path = path;
        self.dirty = false;
        self.version += 1;
        self.cursor = Pos::default();
        self.want_col = 0;
        self.mode = Mode::Navigate;
        self.prompt = None;
        self.picker = None;
        self.menu = None;
        self.delete_marks.clear();
        self.clear_markers();
        self.history = History::default();
    }

    fn write_to(&mut self, path: String) {
        let text = self.doc.to_text();
        match self.storage.write_file(&path, &text) {
            Ok(()) => {
                self.dirty = false;
                self.message = Some(format!("{} {path}", self.t("Saved", "저장했습니다:")));
                self.path = Some(path);
            }
            Err(e) => self.message = Some(format!("{}: {e}", self.t("Cannot save", "저장할 수 없습니다"))),
        }
    }

    // ----- editing primitives -----

    fn begin_tx(&mut self) {
        self.tx = Some(Step { edits: Vec::new(), before: self.cursor, after: self.cursor });
    }

    fn end_tx(&mut self) {
        if let Some(mut s) = self.tx.take() {
            s.after = self.cursor;
            self.history.record(s);
        }
    }

    fn apply(&mut self, e: Edit) {
        if e.removed.is_empty() && e.inserted.is_empty() {
            return;
        }
        if !self.doc.apply(&e) {
            debug_assert!(false, "edit does not match the document: {e:?}");
            return;
        }
        self.cursor = e.adjust(self.cursor);
        for m in &mut self.cursor_markers {
            *m = e.adjust(*m);
        }
        self.cursor_markers.sort();
        self.cursor_markers.dedup();
        for l in [&mut self.src, &mut self.dst].into_iter().flatten() {
            *l = e.adjust(Pos::new(*l, 0)).line;
        }
        if let Some(w) = &mut self.window {
            w.anchor = e.adjust(w.anchor);
        }
        self.version += 1;
        self.dirty = true;
        match &mut self.tx {
            Some(s) => s.edits.push(e),
            None => {
                let before = self.cursor;
                self.history.record(Step { edits: vec![e], before, after: before });
            }
        }
    }

    fn max_col(&self, line: usize) -> usize {
        self.doc.line_len(line).saturating_sub(1)
    }

    fn clamp_cursor(&mut self) {
        self.cursor.line = self.cursor.line.min(self.doc.line_count() - 1);
        self.cursor.col = self.cursor.col.min(self.max_col(self.cursor.line));
    }

    fn do_move(&mut self, m: Move) {
        let Pos { mut line, mut col } = self.cursor;
        match m {
            Move::Left => {
                col = col.saturating_sub(1);
                self.want_col = col;
            }
            Move::Right => {
                if col < self.max_col(line) {
                    col += 1;
                }
                self.want_col = col;
            }
            Move::Up | Move::Down => {
                if m == Move::Up && line > 0 {
                    line -= 1;
                } else if m == Move::Down && line + 1 < self.doc.line_count() {
                    line += 1;
                }
                col = self.want_col.min(self.max_col(line));
            }
            Move::First => {
                col = 0;
                self.want_col = 0;
            }
            Move::Last => {
                col = self.max_col(line);
                self.want_col = usize::MAX;
            }
        }
        self.cursor = Pos::new(line, col);
        self.last_move = Some(m);
    }

    fn undo(&mut self) {
        let Some(step) = self.history.take_undo() else {
            return self.say("Nothing to undo", "되돌릴 내용이 없습니다");
        };
        for e in step.edits.iter().rev() {
            self.doc.apply(&e.inverse());
        }
        self.cursor = step.before;
        self.after_history();
        self.history.push_redo(step);
        self.say("Undone", "되돌렸습니다");
    }

    fn redo(&mut self) {
        let Some(step) = self.history.take_redo() else {
            return self.say("Nothing to redo", "다시 실행할 내용이 없습니다");
        };
        for e in &step.edits {
            self.doc.apply(e);
        }
        self.cursor = step.after;
        self.after_history();
        self.history.push_undo(step);
        self.say("Redone", "다시 실행했습니다");
    }

    fn after_history(&mut self) {
        self.version += 1;
        self.dirty = true;
        self.clamp_cursor();
        self.want_col = self.cursor.col;
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    fn clear_markers(&mut self) {
        self.cursor_markers.clear();
        self.src = None;
        self.dst = None;
    }

    fn ask(&mut self, kind: PromptKind, label: String, init: &str) {
        self.prompt = Some(Prompt { kind, label, input: init.to_string(), cur: glen(init), hint: String::new(), confirm: None });
    }

    // ----- key dispatch -----

    pub fn handle(&mut self, key: Key) {
        if key == Key::ShiftToggle {
            self.shift = !self.shift;
            return;
        }
        let key = match key {
            Key::Char(c) if self.shift => Key::Char(c.to_uppercase().next().unwrap_or(c)),
            k => k,
        };
        self.shift = false;
        self.armed = self.guard.take();
        self.message = None;
        if self.menu.is_some() {
            self.menu_key(key);
        } else if self.picker.is_some() {
            self.picker_key(key);
        } else if self.prompt.is_some() {
            self.prompt_key(key);
        } else if let Some(w) = &self.window {
            match w.phase {
                Phase::Active => self.active_key(key),
                Phase::Waiting => self.waiting_key(key),
                Phase::Searching => self.search_key(key),
            }
        } else {
            match self.mode {
                Mode::Navigate => self.nav_key(key),
                Mode::Delete => self.delete_key(key),
                Mode::Duplicate => self.dup_key(key),
            }
        }
    }

    fn nav_key(&mut self, key: Key) {
        if let Some(m) = move_of(key) {
            return self.do_move(m);
        }
        match key {
            Key::Char('w') => self.open_window(false),
            Key::Char('e') => {
                self.wrap = !self.wrap;
                if self.wrap {
                    self.say("Line wrapping on", "줄 바꿈 표시 켬");
                } else {
                    self.say("Line wrapping off", "줄 바꿈 표시 끔");
                }
            }
            Key::Char('r') => {
                if self.last_move.is_none() {
                    self.say("No movement to repeat yet", "반복할 이동이 아직 없습니다");
                } else {
                    let l = self.t("Repeat last movement how many times", "마지막 이동 반복 횟수");
                    self.ask(PromptKind::RepeatCount, l, "");
                }
            }
            Key::Char('d') => {
                self.mode = Mode::Delete;
                self.delete_marks.clear();
            }
            Key::Char('m') => {
                self.mode = Mode::Duplicate;
                self.clear_markers();
            }
            Key::Char('u') => self.undo(),
            Key::Char('U') => self.redo(),
            Key::Char('O' | 'N' | 'Q') => self.file_command(key),
            _ => {}
        }
    }

    /// Open (O/o), new (N/n), quit (Q/q). With unsaved changes or a
    /// non-empty window the same key must be pressed twice in a row.
    fn file_command(&mut self, key: Key) {
        let Key::Char(c) = key else { return };
        let c = c.to_ascii_uppercase();
        let window_content = self.window.as_ref().is_some_and(|w| !w.is_empty());
        if (self.dirty || window_content) && self.armed != Some(key) {
            self.guard = Some(key);
            let k = match key {
                Key::Char(k) => k,
                _ => c,
            };
            self.message = Some(match (self.lang, c) {
                (Lang::En, 'Q') => format!("Unsaved changes. Press {k} again to quit without saving."),
                (Lang::En, 'N') => format!("Unsaved changes. Press {k} again to discard them."),
                (Lang::En, _) => format!("Unsaved changes. Press {k} again to open another file."),
                (Lang::Ko, 'Q') => format!("저장하지 않은 변경 사항이 있습니다. 저장하지 않고 끝내려면 {k}를 한 번 더 누르세요."),
                (Lang::Ko, 'N') => format!("저장하지 않은 변경 사항이 있습니다. 버리려면 {k}를 한 번 더 누르세요."),
                (Lang::Ko, _) => format!("저장하지 않은 변경 사항이 있습니다. 다른 파일을 열려면 {k}를 한 번 더 누르세요."),
            });
            return;
        }
        match c {
            'Q' => {
                if let Some(w) = self.window.take() {
                    self.completer.learn(&w.text());
                }
                self.end_tx();
                self.quit = true;
            }
            'N' => {
                self.load_document(Document::new(), None);
                self.say("New scratch buffer", "새 스크래치 버퍼");
            }
            _ => {
                let l = self.t("Open file", "열 파일");
                self.ask(PromptKind::OpenPath, l, "");
            }
        }
    }

    fn delete_key(&mut self, key: Key) {
        if let Some(m) = move_of(key) {
            return self.do_move(m);
        }
        match key {
            Key::Char('x' | 'd') => {
                let l = self.cursor.line;
                if !self.delete_marks.remove(&l) {
                    self.delete_marks.insert(l);
                }
            }
            Key::Enter => {
                if self.delete_marks.is_empty() {
                    return self.say("No lines marked", "표시된 줄이 없습니다");
                }
                let n = self.delete_marks.len();
                self.begin_tx();
                let marks: Vec<usize> = self.delete_marks.iter().rev().copied().collect();
                for l in marks {
                    let e = self.doc.delete_line_edit(l);
                    self.apply(e);
                }
                self.clamp_cursor();
                self.end_tx();
                self.delete_marks.clear();
                self.mode = Mode::Navigate;
                self.message = Some(match self.lang {
                    Lang::En => format!("Deleted {n} line(s)"),
                    Lang::Ko => format!("{n}줄을 삭제했습니다"),
                });
            }
            Key::Char('q') => {
                self.delete_marks.clear();
                self.mode = Mode::Navigate;
            }
            _ => {}
        }
    }

    fn dup_key(&mut self, key: Key) {
        if let Some(m) = move_of(key) {
            return self.do_move(m);
        }
        match key {
            Key::Char('r') => {
                let c = self.cursor;
                if let Some(i) = self.cursor_markers.iter().position(|m| *m == c) {
                    self.cursor_markers.remove(i);
                } else {
                    self.cursor_markers.push(c);
                    self.cursor_markers.sort();
                }
            }
            Key::Char('s') => self.src = Some(self.cursor.line),
            Key::Char('d') => self.dst = Some(self.cursor.line),
            Key::Char('w') => {
                if self.markers().is_empty() {
                    self.say("Place a marker first (r, s, d)", "먼저 마커를 배치하세요 (r, s, d)");
                } else {
                    self.open_window(true);
                }
            }
            Key::Char('q') => {
                self.clear_markers();
                self.mode = Mode::Navigate;
            }
            _ => {}
        }
    }

    // ----- window -----

    fn open_window(&mut self, from_duplicate: bool) {
        self.window = Some(Window {
            anchor: self.cursor,
            lines: vec![String::new()],
            cur: Pos::default(),
            phase: Phase::Active,
            rows: self.config.min_rows.max(1),
            from_duplicate,
            completion: None,
            chain: None,
            taken: None,
        });
        self.begin_tx();
    }

    fn win(&mut self) -> &mut Window {
        self.window.as_mut().expect("window is open")
    }

    fn close_window(&mut self) {
        if let Some(w) = self.window.take() {
            self.completer.learn(&w.text());
        }
        self.clamp_cursor();
        self.end_tx();
        self.want_col = self.cursor.col;
    }

    fn at_escape_line(&self) -> bool {
        let w = self.window.as_ref().expect("window is open");
        w.lines[w.cur.line] == self.config.escape
    }

    /// Removes the escape line and stops typing.
    fn escape_window(&mut self) {
        let w = self.win();
        let row = w.cur.line;
        if w.lines.len() > 1 {
            w.lines.remove(row);
            w.cur = if row == 0 {
                Pos::default()
            } else {
                Pos::new(row - 1, glen(&w.lines[row - 1]))
            };
        } else {
            w.lines[0].clear();
            w.cur = Pos::default();
        }
        self.enter_waiting();
    }

    fn enter_waiting(&mut self) {
        let w = self.win();
        w.phase = Phase::Waiting;
        w.completion = None;
        let text = w.text();
        self.completer.learn(&text);
    }

    fn win_newline(&mut self) {
        let w = self.win();
        let row = w.cur.line;
        let b = gbyte(&w.lines[row], w.cur.col);
        let rest = w.lines[row].split_off(b);
        w.lines.insert(row + 1, rest);
        w.cur = Pos::new(row + 1, 0);
        w.grow();
    }

    fn win_insert(&mut self, s: &str) {
        let w = self.win();
        let Pos { line, col } = w.cur;
        insert_at(&mut w.lines[line], col, s);
        w.cur.col += glen(s);
    }

    /// Completion candidates for the word before the window cursor: words of
    /// the window itself, then the session history and nearby document words.
    fn completion_candidates(&self) -> Vec<String> {
        let w = self.window.as_ref().expect("window is open");
        let line = &w.lines[w.cur.line];
        let (start, prefix) = word_prefix(line, w.cur.col);
        if prefix.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<String> = Vec::new();
        for (i, l) in w.lines.iter().enumerate().rev() {
            for (a, b) in word_spans(l).into_iter().rev() {
                if i == w.cur.line && a == start {
                    continue;
                }
                let word = gslice(l, a, b);
                if word.len() > prefix.len() && word.starts_with(prefix) && !out.iter().any(|o| o == word) {
                    out.push(word.to_string());
                }
            }
        }
        for c in self.completer.candidates(prefix, &self.doc, self.cursor) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }

    fn accept_completion(&mut self) {
        let w = self.win();
        let Some(c) = w.completion.take() else { return };
        let item = &c.items[c.index];
        let line = &mut w.lines[w.cur.line];
        let (start, _) = word_prefix(line, w.cur.col);
        let a = gbyte(line, start);
        let b = gbyte(line, w.cur.col);
        line.replace_range(a..b, item);
        w.cur.col = start + glen(item);
    }

    fn active_key(&mut self, key: Key) {
        if let Some(c) = &mut self.win().completion {
            let n = c.items.len();
            match key {
                Key::Char('e' | 'p') | Key::Up => {
                    c.index = (c.index + n - 1) % n;
                    return;
                }
                Key::Char('f' | 'k') | Key::Down => {
                    c.index = (c.index + 1) % n;
                    return;
                }
                Key::Char('l') => return self.accept_completion(),
                Key::Backspace | Key::Esc => {
                    self.win().completion = None;
                    return;
                }
                Key::Enter | Key::ForceNewline => {
                    self.win().completion = None;
                    return self.win_newline();
                }
                _ => self.win().completion = None,
            }
        }
        match key {
            Key::Char(c) => self.win_insert(c.encode_utf8(&mut [0; 4])),
            Key::Tab => self.win_insert("\t"),
            Key::Enter => {
                if self.at_escape_line() {
                    self.escape_window();
                } else {
                    let items = self.completion_candidates();
                    if items.is_empty() {
                        self.win_newline();
                    } else {
                        self.win().completion = Some(Completion { items, index: 0 });
                    }
                }
            }
            Key::ForceNewline => {
                if self.at_escape_line() {
                    self.escape_window();
                } else {
                    self.win_newline();
                }
            }
            Key::Backspace => {
                let w = self.win();
                let Pos { line, col } = w.cur;
                if col > 0 {
                    remove_at(&mut w.lines[line], col - 1);
                    w.cur.col -= 1;
                } else if line > 0 {
                    let cur = w.lines.remove(line);
                    w.cur = Pos::new(line - 1, glen(&w.lines[line - 1]));
                    w.lines[line - 1].push_str(&cur);
                }
            }
            Key::Delete => {
                let w = self.win();
                let Pos { line, col } = w.cur;
                if col < glen(&w.lines[line]) {
                    remove_at(&mut w.lines[line], col);
                } else if line + 1 < w.lines.len() {
                    let next = w.lines.remove(line + 1);
                    w.lines[line].push_str(&next);
                }
            }
            Key::Esc => self.enter_waiting(),
            Key::Left | Key::Ctrl('b') => {
                let w = self.win();
                if w.cur.col > 0 {
                    w.cur.col -= 1;
                } else if w.cur.line > 0 {
                    w.cur.line -= 1;
                    w.cur.col = glen(&w.lines[w.cur.line]);
                }
            }
            Key::Right | Key::Ctrl('f') => {
                let w = self.win();
                if w.cur.col < glen(&w.lines[w.cur.line]) {
                    w.cur.col += 1;
                } else if w.cur.line + 1 < w.lines.len() {
                    w.cur = Pos::new(w.cur.line + 1, 0);
                }
            }
            Key::Up | Key::Ctrl('p') => {
                let w = self.win();
                if w.cur.line > 0 {
                    w.cur.line -= 1;
                    w.cur.col = w.cur.col.min(glen(&w.lines[w.cur.line]));
                }
            }
            Key::Down | Key::Ctrl('n') => {
                let w = self.win();
                if w.cur.line + 1 < w.lines.len() {
                    w.cur.line += 1;
                    w.cur.col = w.cur.col.min(glen(&w.lines[w.cur.line]));
                }
            }
            Key::Home | Key::Ctrl('a') => self.win().cur.col = 0,
            Key::End | Key::Ctrl('e') => {
                let w = self.win();
                w.cur.col = glen(&w.lines[w.cur.line]);
            }
            Key::InputModeToggle => self.text_field_unavailable(),
            _ => {}
        }
    }

    fn text_field_unavailable(&mut self) {
        self.say(
            "Text-field input needs a GUI or web frontend; staying in key-code mode",
            "텍스트 필드 입력은 GUI 또는 웹 환경에서만 지원됩니다. 키 코드 모드를 유지합니다",
        );
    }

    fn waiting_key(&mut self, key: Key) {
        match key {
            Key::Char('i') => self.finish(Finish::Insert),
            Key::Char('a') => self.finish(Finish::Append),
            Key::Char('d') => self.finish(Finish::Discard),
            Key::Char('f') => {
                let w = self.win();
                w.phase = Phase::Searching;
                w.chain = None;
                self.chain_step();
            }
            Key::Char('r') => self.take_line(),
            Key::Char('b') => {
                let l = self.t("Take how many characters", "가져올 글자 수");
                self.ask(PromptKind::TakeCount, l, "");
            }
            Key::Char('s') => {
                if self.win().is_empty() {
                    self.say("The window is empty", "창이 비어 있습니다");
                } else {
                    let l = self.t("Snippet name", "스니펫 이름");
                    self.ask(PromptKind::SnippetName, l, "");
                }
            }
            Key::Char('l') => self.open_picker(PickKind::Replace),
            Key::Char('p') => self.open_picker(PickKind::Append),
            Key::Char('e') => self.win().phase = Phase::Active,
            Key::Char('c') => {
                let l = self.t("Window size: rows", "창 크기: 줄 수");
                let init = self.config.min_rows.to_string();
                self.ask(PromptKind::WindowSize, l, &init);
            }
            Key::Char('D') => {
                if self.snippets.is_empty() {
                    self.say("No snippets saved", "저장된 스니펫이 없습니다");
                } else {
                    self.menu = Some(SnippetMenu { index: 0 });
                }
            }
            Key::Char('S') => {
                let l = self.t("Save as file name", "저장할 파일 이름");
                let init = self.file_name().unwrap_or_default();
                self.ask(PromptKind::SaveName, l, &init);
            }
            Key::Char('q' | 'n' | 'o' | 'Q' | 'N' | 'O') => self.file_command(key),
            Key::InputModeToggle => self.text_field_unavailable(),
            _ => {}
        }
    }

    /// Unique marker lines, last first.
    /// Duplicate-origin targets in line order: the start of every marker
    /// line after `r`, every marker otherwise.
    fn dup_targets(&self, taken: Option<Taken>) -> Vec<Pos> {
        if taken == Some(Taken::Lines) {
            let mut v: Vec<Pos> = self.markers().iter().map(|p| Pos::new(p.line, 0)).collect();
            v.dedup();
            v
        } else {
            self.markers()
        }
    }

    /// Text for each duplicate-origin target, in line order. When `r` / `b`
    /// filled the window and it still has one line per target, line `i`
    /// goes to target `i`; otherwise every target gets the whole text.
    /// The flag is true when each target gets its own line.
    fn dup_writes(&self) -> (Vec<(Pos, String)>, bool) {
        let w = self.window.as_ref().expect("window is open");
        let targets = self.dup_targets(w.taken);
        if w.taken.is_some() && w.lines.len() == targets.len() {
            (targets.into_iter().zip(w.lines.iter().cloned()).collect(), true)
        } else {
            let text = w.text();
            (targets.into_iter().map(|p| (p, text.clone())).collect(), false)
        }
    }

    fn marker_lines_desc(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.markers().iter().map(|p| p.line).collect();
        v.dedup();
        v.reverse();
        v
    }

    fn finish(&mut self, how: Finish) {
        let w = self.window.as_ref().expect("window is open");
        let text = w.text();
        let dup = w.from_duplicate;
        match how {
            Finish::Insert => {
                if dup {
                    for (p, t) in self.dup_writes().0.into_iter().rev() {
                        self.apply(Edit::insert(p, t));
                    }
                } else if !text.is_empty() {
                    self.apply(Edit::insert(self.cursor, text.clone()));
                    let end = advance(self.cursor, &text);
                    self.cursor = Pos::new(end.line, end.col.saturating_sub(1));
                }
            }
            Finish::Append => {
                if dup {
                    let (mut writes, per_target) = self.dup_writes();
                    // Several targets on one line append once: their own
                    // lines joined in order, or the shared text.
                    writes.dedup_by(|b, a| {
                        let same = a.0.line == b.0.line;
                        if same && per_target {
                            a.1.push_str(&b.1);
                        }
                        same
                    });
                    for (p, t) in writes.into_iter().rev() {
                        let at = Pos::new(p.line, self.doc.line_len(p.line));
                        self.apply(Edit::insert(at, t));
                    }
                } else if !text.is_empty() {
                    let at = Pos::new(self.cursor.line, self.doc.line_len(self.cursor.line));
                    self.apply(Edit::insert(at, text.clone()));
                    let end = advance(Pos::new(self.cursor.line, 0), &text);
                    self.cursor = Pos::new(end.line, usize::MAX);
                }
            }
            Finish::Discard => {
                let lines = if dup { self.marker_lines_desc() } else { vec![self.cursor.line] };
                for l in lines {
                    if self.doc.line(l).is_empty() && self.doc.line_count() > 1 {
                        let e = self.doc.delete_line_edit(l);
                        self.apply(e);
                    }
                }
            }
        }
        self.close_window();
    }

    /// Duplicate origin: moves what `r` / `b` took from the targets (in line
    /// order) into the window, one line each.
    fn take_into_window(&mut self, kind: Taken, taken: Vec<String>) {
        let w = self.win();
        if w.is_empty() {
            w.lines = taken;
        } else {
            w.lines.extend(taken);
        }
        w.taken = Some(kind);
        let last = w.lines.len() - 1;
        w.cur = Pos::new(last, glen(&w.lines[last]));
        w.grow();
    }

    /// `r`: move the current line into the window (duplicate origin: the
    /// line of every marker, in line order, one window line each).
    fn take_line(&mut self) {
        if self.win().from_duplicate {
            let targets = self.dup_targets(Some(Taken::Lines));
            let taken: Vec<String> = targets.iter().map(|p| self.doc.line(p.line).to_string()).collect();
            for (p, t) in targets.into_iter().zip(taken.iter()).rev() {
                self.apply(Edit::delete(p, t.clone()));
            }
            return self.take_into_window(Taken::Lines, taken);
        }
        let l = self.cursor.line;
        let t = self.doc.line(l).to_string();
        self.apply(Edit::delete(Pos::new(l, 0), t.clone()));
        self.cursor.col = 0;
        let w = self.win();
        if w.is_empty() {
            w.lines[0] = t;
        } else {
            w.lines.push(t);
        }
        let last = w.lines.len() - 1;
        w.cur = Pos::new(last, glen(&w.lines[last]));
        w.grow();
    }

    /// `b`: move `k` characters starting at the cursor to the end of the
    /// window (duplicate origin: from every marker, in line order, one
    /// window line each).
    fn take_chars(&mut self, k: usize) {
        if self.win().from_duplicate {
            let targets = self.dup_targets(Some(Taken::Chars));
            let taken: Vec<String> =
                targets.iter().map(|p| gslice(self.doc.line(p.line), p.col, p.col + k).to_string()).collect();
            for (p, t) in targets.into_iter().zip(taken.iter()).rev() {
                self.apply(Edit::delete(p, t.clone()));
            }
            return self.take_into_window(Taken::Chars, taken);
        }
        let p = self.cursor;
        let taken = gslice(self.doc.line(p.line), p.col, p.col + k).to_string();
        self.apply(Edit::delete(p, taken.clone()));
        let w = self.win();
        let last = w.lines.len() - 1;
        w.lines[last].push_str(&taken);
        w.cur = Pos::new(last, glen(&w.lines[last]));
        self.clamp_cursor();
    }

    fn open_picker(&mut self, kind: PickKind) {
        if self.snippets.is_empty() {
            self.say("No snippets saved", "저장된 스니펫이 없습니다");
        } else {
            self.picker = Some(Picker { kind, filter: String::new(), index: 0 });
        }
    }

    fn picker_key(&mut self, key: Key) {
        let n = self.picker_names().len();
        let p = self.picker.as_mut().expect("picker is open");
        match key {
            Key::Left | Key::Up | Key::Ctrl('p') => {
                if n > 0 {
                    p.index = (p.index + n - 1) % n;
                }
            }
            Key::Right | Key::Down | Key::Ctrl('n') | Key::Tab => {
                if n > 0 {
                    p.index = (p.index + 1) % n;
                }
            }
            Key::Backspace => {
                p.filter.pop();
                p.index = 0;
            }
            Key::Char(c) => {
                p.filter.push(c);
                p.index = 0;
            }
            Key::Esc => self.picker = None,
            Key::Enter => {
                let names = self.picker_names();
                let p = self.picker.take().expect("picker is open");
                let Some(name) = names.get(p.index) else {
                    return self.say("No snippet matches", "일치하는 스니펫이 없습니다");
                };
                let text = self.snippets[name].clone();
                let w = self.win();
                match p.kind {
                    PickKind::Replace => w.set_text(&text),
                    PickKind::Append => {
                        let t = w.text() + &text;
                        w.set_text(&t);
                    }
                }
            }
            Key::InputModeToggle => self.text_field_unavailable(),
            _ => {}
        }
    }

    fn menu_key(&mut self, key: Key) {
        let n = self.snippets.len();
        let m = self.menu.as_mut().expect("menu is open");
        match key {
            Key::Char('j') | Key::Down => m.index = (m.index + 1).min(n.saturating_sub(1)),
            Key::Char('k') | Key::Up => m.index = m.index.saturating_sub(1),
            Key::Char('x' | 'd') => {
                let idx = m.index;
                if let Some(name) = self.snippets.keys().nth(idx).cloned() {
                    self.snippets.remove(&name);
                    if let Err(e) = self.storage.save_snippets(&self.snippets) {
                        self.message = Some(e);
                    } else {
                        self.message = Some(format!("{} {name}", self.t("Deleted snippet", "스니펫 삭제:")));
                    }
                }
                if self.snippets.is_empty() {
                    self.menu = None;
                } else if let Some(m) = &mut self.menu {
                    m.index = m.index.min(self.snippets.len() - 1);
                }
            }
            Key::Char('q') | Key::Esc => self.menu = None,
            _ => {}
        }
    }

    fn prompt_key(&mut self, key: Key) {
        let p = self.prompt.as_mut().expect("prompt is open");
        p.hint.clear();
        match key {
            Key::Char(c) => {
                insert_at(&mut p.input, p.cur, c.encode_utf8(&mut [0; 4]));
                p.cur += 1;
            }
            Key::Tab => {
                if p.kind == PromptKind::OpenPath {
                    self.complete_path();
                }
            }
            Key::Backspace => {
                if p.cur > 0 {
                    remove_at(&mut p.input, p.cur - 1);
                    p.cur -= 1;
                }
            }
            Key::Delete => {
                if p.cur < glen(&p.input) {
                    remove_at(&mut p.input, p.cur);
                }
            }
            Key::Left | Key::Ctrl('b') => p.cur = p.cur.saturating_sub(1),
            Key::Right | Key::Ctrl('f') => p.cur = (p.cur + 1).min(glen(&p.input)),
            Key::Home | Key::Ctrl('a') => p.cur = 0,
            Key::End | Key::Ctrl('e') => p.cur = glen(&p.input),
            Key::Esc => self.prompt = None,
            Key::Enter | Key::ForceNewline => {
                let p = self.prompt.take().expect("prompt is open");
                self.submit(p);
            }
            Key::InputModeToggle => self.text_field_unavailable(),
            _ => {}
        }
    }

    /// Tab in the open-file prompt: completes the path before the cursor
    /// from the entries of its directory. One match is completed (with a
    /// trailing `/` for a directory); several are completed to their common
    /// prefix and listed in the hint. Hidden entries are offered only when
    /// the typed name starts with `.`; case is ignored when nothing matches
    /// exactly.
    fn complete_path(&mut self) {
        let p = self.prompt.as_ref().expect("prompt is open");
        let before = p.input[..gbyte(&p.input, p.cur)].to_string();
        if before == "~" {
            let p = self.prompt.as_mut().expect("prompt is open");
            insert_at(&mut p.input, p.cur, "/");
            p.cur += 1;
            return;
        }
        let split = before.rfind('/').map_or(0, |i| i + 1);
        let (dir, prefix) = before.split_at(split);
        let entries = self.storage.list_dir(dir);
        let hidden_ok = prefix.starts_with('.');
        let pick = |fold: bool| -> Vec<(String, bool)> {
            let low = prefix.to_lowercase();
            let mut v: Vec<_> = entries
                .iter()
                .filter(|(n, _)| hidden_ok || !n.starts_with('.'))
                .filter(|(n, _)| if fold { n.to_lowercase().starts_with(&low) } else { n.starts_with(prefix) })
                .cloned()
                .collect();
            v.sort();
            v
        };
        let mut found = pick(false);
        if found.is_empty() {
            found = pick(true);
        }
        let (fill, hint) = match found.as_slice() {
            [] => (None, self.t("(no match)", "(일치 없음)").to_string()),
            [(name, is_dir)] => (Some(format!("{name}{}", if *is_dir { "/" } else { "" })), String::new()),
            many => {
                let common = common_prefix(many.iter().map(|(n, _)| n.as_str()));
                let fill = (glen(&common) > glen(prefix)).then_some(common);
                const SHOWN: usize = 40;
                let mut list: Vec<String> =
                    many.iter().take(SHOWN).map(|(n, d)| format!("{n}{}", if *d { "/" } else { "" })).collect();
                if many.len() > SHOWN {
                    list.push(format!("… (+{})", many.len() - SHOWN));
                }
                (fill, list.join("  "))
            }
        };
        let p = self.prompt.as_mut().expect("prompt is open");
        if let Some(fill) = fill {
            let after = p.input[before.len()..].to_string();
            p.input = format!("{dir}{fill}{after}");
            p.cur = glen(dir) + glen(&fill);
        }
        p.hint = hint;
    }

    fn submit(&mut self, p: Prompt) {
        let input = p.input.trim().to_string();
        let bad_number = |s: &mut Self| s.say("Enter a positive number", "양의 정수를 입력하세요");
        match p.kind.clone() {
            PromptKind::RepeatCount => match input.parse::<usize>() {
                Ok(n) if n > 0 => {
                    if let Some(m) = self.last_move {
                        for _ in 0..n.min(1_000_000) {
                            self.do_move(m);
                        }
                    }
                }
                _ => bad_number(self),
            },
            PromptKind::OpenPath => {
                if !input.is_empty() {
                    self.open(&input);
                }
            }
            PromptKind::TakeCount => match input.parse::<usize>() {
                Ok(n) if n > 0 => self.take_chars(n),
                _ => bad_number(self),
            },
            PromptKind::SnippetName => {
                if input.is_empty() {
                    return self.say("A snippet needs a name", "스니펫 이름이 필요합니다");
                }
                let text = self.win().text();
                self.snippets.insert(input.clone(), text);
                match self.storage.save_snippets(&self.snippets) {
                    Ok(()) => self.message = Some(format!("{} {input}", self.t("Saved snippet", "스니펫 저장:"))),
                    Err(e) => self.message = Some(e),
                }
            }
            PromptKind::WindowSize => {
                // The window always spans the line area, so only its height is set.
                match input.parse::<usize>() {
                    Ok(h) if h > 0 => self.config.min_rows = h,
                    _ => return bad_number(self),
                }
                let rows = self.config.min_rows;
                if let Some(w) = &mut self.window {
                    w.rows = w.rows.max(rows);
                }
                let l = self.t("Escape pattern", "이스케이프 패턴");
                let init = self.config.escape.clone();
                self.ask(PromptKind::EscapePattern, l, &init);
            }
            PromptKind::EscapePattern => {
                // Keep the pattern exactly as typed (only the outer prompt
                // trimming applies), but it must not be empty.
                if input.is_empty() {
                    return self.say("The escape pattern cannot be empty", "이스케이프 패턴은 비울 수 없습니다");
                }
                self.config.escape = input.clone();
                self.message = Some(format!("{} '{input}'", self.t("Escape pattern:", "이스케이프 패턴:")));
            }
            PromptKind::SaveName => {
                if input.is_empty() {
                    return self.say("A file name is needed", "파일 이름이 필요합니다");
                }
                match self.path.clone() {
                    Some(path) if self.file_name().as_deref() == Some(input.as_str()) => self.write_to(path),
                    path => {
                        let dir = path
                            .as_deref()
                            .and_then(|p| Path::new(p).parent())
                            .map(|d| d.to_string_lossy().into_owned())
                            .filter(|d| !d.is_empty())
                            .unwrap_or_else(|| ".".into());
                        let l = self.t("Save in directory", "저장할 디렉터리");
                        self.ask(PromptKind::SaveDir(input), l, &dir);
                    }
                }
            }
            PromptKind::SaveDir(name) => {
                let full = if input.is_empty() {
                    name
                } else {
                    Path::new(&input).join(&name).to_string_lossy().into_owned()
                };
                if self.storage.exists(&full) && p.confirm.as_deref() != Some(full.as_str()) {
                    self.message = Some(match self.lang {
                        Lang::En => format!("{full} exists. Press Enter again to overwrite it."),
                        Lang::Ko => format!("{full} 파일이 이미 있습니다. 덮어쓰려면 Enter를 한 번 더 누르세요."),
                    });
                    self.prompt = Some(Prompt { confirm: Some(full), ..p });
                    return;
                }
                self.write_to(full);
            }
        }
    }

    // ----- chain search -----

    /// First word starting at or after `from`.
    fn next_word_from(&self, from: Pos) -> Option<(Pos, Pos)> {
        for l in from.line..self.doc.line_count() {
            for (a, b) in word_spans(self.doc.line(l)) {
                if l > from.line || a >= from.col {
                    return Some((Pos::new(l, a), Pos::new(l, b)));
                }
            }
        }
        None
    }

    fn find_word(&self, word: &str, from: Pos) -> Option<(Pos, Pos)> {
        for l in from.line..self.doc.line_count() {
            let line = self.doc.line(l);
            for (a, b) in word_spans(line) {
                if (l > from.line || a >= from.col) && gslice(line, a, b) == word {
                    return Some((Pos::new(l, a), Pos::new(l, b)));
                }
            }
        }
        None
    }

    fn chain_step(&mut self) {
        let w = self.window.as_ref().expect("window is open");
        let ww: Vec<String> = words(&w.text()).into_iter().map(str::to_string).collect();
        if ww.is_empty() {
            return self.say("The window has no words to search for", "창에 검색할 단어가 없습니다");
        }
        let from = match w.chain.clone().filter(|c| c.at == self.cursor) {
            Some(mut ch) => {
                let last_end = ch.hits.last().expect("chain has a hit").1;
                if ch.word + 1 < ww.len() {
                    if let Some((s, e)) = self.next_word_from(last_end) {
                        if self.doc.text_between(s, e) == ww[ch.word + 1] {
                            ch.hits.push((s, e));
                            ch.word += 1;
                            ch.at = s;
                            self.cursor = s;
                            self.want_col = s.col;
                            self.win().chain = Some(ch);
                            return;
                        }
                    }
                }
                last_end
            }
            None => Pos::new(self.cursor.line, self.cursor.col + 1),
        };
        match self.find_word(&ww[0], from) {
            Some((s, e)) => {
                self.cursor = s;
                self.want_col = s.col;
                self.win().chain = Some(Chain { hits: vec![(s, e)], word: 0, at: s });
            }
            None => {
                self.message = Some(match self.lang {
                    Lang::En => format!("'{}' not found below (search does not wrap)", ww[0]),
                    Lang::Ko => format!("아래에서 '{}'를 찾지 못했습니다 (처음으로 돌아가지 않음)", ww[0]),
                });
            }
        }
    }

    fn search_key(&mut self, key: Key) {
        if let Some(m) = move_of(key) {
            return self.do_move(m);
        }
        match key {
            Key::Char('f') => self.chain_step(),
            Key::Char('F') | Key::Esc => {
                let c = self.cursor;
                let w = self.win();
                w.anchor = c;
                w.phase = Phase::Waiting;
                w.chain = None;
            }
            _ => {}
        }
    }

    // ----- button bar -----

    /// Every key usable in the current state, as `(key : description)` items.
    pub fn bar_items(&self) -> Vec<BarItem> {
        let mut v: Vec<BarItem> = Vec::new();
        let mut it = |key: &str, en: &str, ko: &str, send: Option<Key>| {
            v.push(BarItem { key: key.to_string(), desc: self.lang.pick(en, ko).to_string(), send });
        };
        let c = |ch: char| Some(Key::Char(ch));
        let nav = |it: &mut AddItem| {
            it("h", "left", "왼쪽", c('h'));
            it("j", "down", "아래", c('j'));
            it("k", "up", "위", c('k'));
            it("l", "right", "오른쪽", c('l'));
            it("0", "first char", "첫 글자", c('0'));
            it("-", "last char", "끝 글자", c('-'));
            it("←↓↑→", "move", "이동", None);
        };
        let input_mode = |it: &mut AddItem| {
            it("F2", "key code mode (text field: GUI/web only)", "키 코드 (텍스트 필드: GUI/웹 전용)", Some(Key::InputModeToggle));
        };
        if self.menu.is_some() {
            it("j/↓", "next", "다음", c('j'));
            it("k/↑", "previous", "이전", c('k'));
            it("x/d", "delete snippet", "스니펫 삭제", c('x'));
            it("q/esc", "close", "닫기", c('q'));
            return v;
        }
        if self.picker.is_some() {
            input_mode(&mut it);
            it("←/↑/^p", "previous", "이전", Some(Key::Left));
            it("→/↓/^n/tab", "next", "다음", Some(Key::Right));
            it("text", "filter", "필터", None);
            it("backspace", "erase filter", "필터 지우기", Some(Key::Backspace));
            it("enter", "choose", "선택", Some(Key::Enter));
            it("esc", "cancel", "취소", Some(Key::Esc));
            return v;
        }
        if let Some(p) = &self.prompt {
            let open = p.kind == PromptKind::OpenPath;
            input_mode(&mut it);
            if open {
                it("tab", "complete path", "경로 자동완성", Some(Key::Tab));
            }
            it("enter", "confirm", "확인", Some(Key::Enter));
            it("esc", "cancel", "취소", Some(Key::Esc));
            it("backspace", "erase", "지우기", Some(Key::Backspace));
            it("←/→", "move", "이동", None);
            it("ctrl-a", "line start", "줄 처음", Some(Key::Ctrl('a')));
            it("ctrl-e", "line end", "줄 끝", Some(Key::Ctrl('e')));
            return v;
        }
        if let Some(w) = &self.window {
            match w.phase {
                Phase::Active if w.completion.is_some() => {
                    it("e/p/↑", "previous", "이전 항목", c('e'));
                    it("f/k/↓", "next", "다음 항목", c('f'));
                    it("l", "insert", "입력", c('l'));
                    it("backspace", "leave list", "목록 나가기", Some(Key::Backspace));
                    it("enter", "leave + newline", "나가기 + 줄바꿈", Some(Key::Enter));
                    it("mod-enter", "newline", "줄바꿈", Some(Key::ForceNewline));
                }
                Phase::Active => {
                    input_mode(&mut it);
                    it("tab", "tab", "탭", Some(Key::Tab));
                    let enter = match self.lang {
                        Lang::En => format!("complete / newline; escape line '{}'", self.config.escape),
                        Lang::Ko => format!("자동완성 / 줄바꿈; 이스케이프 줄 '{}'", self.config.escape),
                    };
                    it("enter", &enter, &enter, Some(Key::Enter));
                    it("mod-enter", "newline, no completion", "자동완성 없이 줄바꿈", Some(Key::ForceNewline));
                    it("backspace", "erase", "지우기", Some(Key::Backspace));
                    it("esc", "stop typing", "입력 끝내기", Some(Key::Esc));
                    it("←↓↑→", "move", "이동", None);
                    it("ctrl-a", "line start", "줄 처음", Some(Key::Ctrl('a')));
                    it("ctrl-e", "line end", "줄 끝", Some(Key::Ctrl('e')));
                    it("ctrl-p", "previous line", "이전 행", Some(Key::Ctrl('p')));
                    it("ctrl-n", "next line", "다음 행", Some(Key::Ctrl('n')));
                    it("ctrl-b", "previous column", "이전 열", Some(Key::Ctrl('b')));
                    it("ctrl-f", "next column", "다음 열", Some(Key::Ctrl('f')));
                    return v;
                }
                Phase::Waiting => {
                    it("i", "insert at cursor", "커서 위치에 삽입", c('i'));
                    it("a", "append to line", "줄 끝에 추가", c('a'));
                    it("f", "chain search", "연쇄 검색", c('f'));
                    if w.from_duplicate {
                        it("r", "take marker lines", "마커 줄 가져오기", c('r'));
                        it("b", "take chars at markers", "마커 글자 가져오기", c('b'));
                    } else {
                        it("r", "take line", "줄 가져오기", c('r'));
                        it("b", "take chars", "글자 가져오기", c('b'));
                    }
                    it("d", "discard", "폐기", c('d'));
                    it("s", "save snippet", "스니펫 저장", c('s'));
                    it("p", "append snippet", "스니펫 덧붙이기", c('p'));
                    it("e", "edit again", "다시 편집", c('e'));
                    it("c", "window settings", "창 설정", c('c'));
                    it("l", "load snippet", "스니펫으로 대체", c('l'));
                    it("q", "quit", "종료", c('q'));
                    it("n", "new file", "새 파일", c('n'));
                    it("o", "open file", "파일 열기", c('o'));
                    it("D", "snippet menu", "스니펫 메뉴", c('D'));
                    it("S", "save file", "파일 저장", c('S'));
                    let shift = if self.shift { "shift ●" } else { "shift" };
                    it(shift, "one-shot shift", "1회 shift", Some(Key::ShiftToggle));
                    input_mode(&mut it);
                }
                Phase::Searching => {
                    it("f", "next match", "다음 검색", c('f'));
                    it("F/esc", "show window here", "여기에 창 표시", c('F'));
                    nav(&mut it);
                }
            }
            return v;
        }
        match self.mode {
            Mode::Navigate => {
                it("w", "window", "창", c('w'));
                it("e", "wrap", "줄 바꿈", c('e'));
                it("r", "repeat move", "이동 반복", c('r'));
                it("d", "delete mode", "삭제 모드", c('d'));
                it("m", "duplicate mode", "복제 모드", c('m'));
                it("u", "undo", "실행 취소", c('u'));
                it("U", "redo", "다시 실행", c('U'));
                nav(&mut it);
                it("O", "open", "열기", c('O'));
                it("N", "new", "새로 만들기", c('N'));
                it("Q", "quit", "종료", c('Q'));
            }
            Mode::Delete => {
                it("x/d", "mark line", "줄 표시", c('x'));
                it("enter", "delete marked", "표시한 줄 삭제", Some(Key::Enter));
                it("q", "back", "돌아가기", c('q'));
                nav(&mut it);
            }
            Mode::Duplicate => {
                it("r", "cursor marker", "커서 마커", c('r'));
                it("s", "src marker", "src 마커", c('s'));
                it("d", "dst marker", "dst 마커", c('d'));
                it("w", "window", "창", c('w'));
                it("q", "back", "돌아가기", c('q'));
                nav(&mut it);
            }
        }
        v
    }
}
