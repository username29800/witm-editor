//! The modal editing state machine. Frontends turn input into [`Key`]s,
//! call [`Editor::handle`] and draw from the public state.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;

use crate::i18n::Lang;
use crate::buffer::{Document, Edit, History, Pos, Transaction};
use crate::text::{gbyte, glen, is_ws, word_spans, words};

/// Normalised input. Frontends map physical keys and button-bar clicks here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    /// Shift/Ctrl/Alt/Super + Enter: newline that bypasses completion.
    ForceNewline,
    Tab,
    Backspace,
    Esc,
    Up,
    Down,
    Left,
    Right,
    Ctrl(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Down,
    Up,
    Right,
    LineStart,
    LineEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Navigate,
    Delete,
    Duplicate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Active,
    Waiting,
    /// Chained keyword search: the window is hidden.
    Searching,
}

#[derive(Clone, Debug, Default)]
pub struct Completion {
    pub items: Vec<String>,
    pub selected: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct SearchState {
    /// How many leading window words the current chain has matched.
    pub matched: usize,
    pub phrase_start: Pos,
    pub start: Pos,
    pub end: Pos,
}

#[derive(Clone, Debug)]
pub struct Window {
    pub lines: Vec<String>,
    /// Insertion cursor inside the window (col may equal line length).
    pub cur: Pos,
    pub phase: Phase,
    pub from_duplicate: bool,
    pub completion: Completion,
    pub search: Option<SearchState>,
}

impl Window {
    fn new(from_duplicate: bool) -> Self {
        Window {
            lines: vec![String::new()],
            cur: Pos::default(),
            phase: Phase::Active,
            from_duplicate,
            completion: Completion::default(),
            search: None,
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    fn is_blank(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    fn set_text(&mut self, text: &str) {
        self.lines = text.split('\n').map(str::to_owned).collect();
        self.cur_to_end();
    }

    fn append_lines(&mut self, text: &str) {
        if self.is_blank() {
            self.set_text(text);
        } else {
            self.lines.extend(text.split('\n').map(str::to_owned));
            self.cur_to_end();
        }
    }

    fn cur_to_end(&mut self) {
        let l = self.lines.len() - 1;
        self.cur = Pos::new(l, glen(&self.lines[l]));
    }

    fn line_len(&self) -> usize {
        glen(&self.lines[self.cur.line])
    }

    fn insert_char(&mut self, c: char) {
        let line = &mut self.lines[self.cur.line];
        let b = gbyte(line, self.cur.col);
        line.insert(b, c);
        self.cur.col = glen(&line[..b + c.len_utf8()]);
    }

    fn newline(&mut self) {
        let line = &mut self.lines[self.cur.line];
        let tail = line.split_off(gbyte(line, self.cur.col));
        self.lines.insert(self.cur.line + 1, tail);
        self.cur = Pos::new(self.cur.line + 1, 0);
    }

    fn backspace(&mut self) {
        if self.cur.col > 0 {
            let line = &mut self.lines[self.cur.line];
            let (a, b) = (gbyte(line, self.cur.col - 1), gbyte(line, self.cur.col));
            line.replace_range(a..b, "");
            self.cur.col -= 1;
        } else if self.cur.line > 0 {
            let line = self.lines.remove(self.cur.line);
            self.cur.line -= 1;
            self.cur.col = glen(&self.lines[self.cur.line]);
            self.lines[self.cur.line].push_str(&line);
        }
    }

    /// `(byte start, prefix)` of the word being typed before the cursor.
    fn prefix(&self) -> (usize, String) {
        let line = &self.lines[self.cur.line];
        let b = gbyte(line, self.cur.col);
        let start = line[..b].rfind(is_ws).map(|i| i + 1).unwrap_or(0);
        (start, line[start..b].to_owned())
    }

    fn accept(&mut self, word: &str) {
        let (start, _) = self.prefix();
        let line = &mut self.lines[self.cur.line];
        let b = gbyte(line, self.cur.col);
        line.replace_range(start..b, word);
        self.cur.col = glen(&line[..start + word.len()]);
    }

    fn mv(&mut self, key: Key) {
        let n = self.lines.len();
        match key {
            Key::Left | Key::Ctrl('b') => {
                if self.cur.col > 0 {
                    self.cur.col -= 1;
                } else if self.cur.line > 0 {
                    self.cur.line -= 1;
                    self.cur.col = self.line_len();
                }
            }
            Key::Right | Key::Ctrl('f') => {
                if self.cur.col < self.line_len() {
                    self.cur.col += 1;
                } else if self.cur.line + 1 < n {
                    self.cur = Pos::new(self.cur.line + 1, 0);
                }
            }
            Key::Up | Key::Ctrl('p') => {
                if self.cur.line > 0 {
                    self.cur.line -= 1;
                    self.cur.col = self.cur.col.min(self.line_len());
                }
            }
            Key::Down | Key::Ctrl('n') => {
                if self.cur.line + 1 < n {
                    self.cur.line += 1;
                    self.cur.col = self.cur.col.min(self.line_len());
                }
            }
            Key::Ctrl('a') => self.cur.col = 0,
            Key::Ctrl('e') => self.cur.col = self.line_len(),
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowConfig {
    pub width: u16,
    pub height: u16,
    pub escape: String,
}

impl Default for WindowConfig {
    fn default() -> Self {
        WindowConfig { width: 40, height: 8, escape: ".".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKind {
    Repeat,
    TakeChars,
    SnippetSave,
    SnippetLoad,
    SnippetAppend,
    SaveName,
    SaveDir { name: String },
    WindowSize,
    WindowEscape,
    OpenPath,
}

#[derive(Clone, Debug)]
pub struct Prompt {
    pub kind: PromptKind,
    pub label: String,
    pub input: String,
}

/// Duplicate-mode markers. Range markers are derived from `src..=dst`.
#[derive(Clone, Debug, Default)]
pub struct DupMarkers {
    pub cursors: Vec<Pos>,
    pub src: Option<usize>,
    pub dst: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiState {
    Navigate,
    Delete,
    Duplicate,
    WindowActive,
    WindowWaiting,
    WindowSearching,
    Prompt,
    SnippetMenu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarAction {
    Key(Key),
    /// One-shot shift: the next bar button is sent shifted.
    ShiftLatch,
    /// Key-code / text-field input mode switch (text field needs GUI/web).
    InputModeToggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarItem {
    pub label: &'static str,
    pub action: BarAction,
    pub enabled: bool,
}

/// Host services, so the core stays free of terminal and file-system code.
pub trait Storage {
    fn read_file(&mut self, path: &str) -> Result<String, String>;
    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String>;
    fn load_snippets(&mut self) -> BTreeMap<String, String>;
    fn save_snippets(&mut self, snippets: &BTreeMap<String, String>) -> Result<(), String>;
}

#[derive(Default, Debug)]
pub struct MemoryData {
    pub files: BTreeMap<String, String>,
    pub snippets: BTreeMap<String, String>,
}

/// In-memory storage for tests and hosts without a file system.
#[derive(Clone, Default, Debug)]
pub struct MemoryStorage(pub Rc<RefCell<MemoryData>>);

impl Storage for MemoryStorage {
    fn read_file(&mut self, path: &str) -> Result<String, String> {
        self.0.borrow().files.get(path).cloned().ok_or_else(|| "file not found".into())
    }
    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        self.0.borrow_mut().files.insert(path.into(), contents.into());
        Ok(())
    }
    fn load_snippets(&mut self) -> BTreeMap<String, String> {
        self.0.borrow().snippets.clone()
    }
    fn save_snippets(&mut self, s: &BTreeMap<String, String>) -> Result<(), String> {
        self.0.borrow_mut().snippets = s.clone();
        Ok(())
    }
}

const MAX_COMPLETIONS: usize = 8;
const MAX_REPEAT: usize = 1_000_000;

pub struct Editor {
    pub doc: Document,
    pub cursor: Pos,
    pub path: Option<String>,
    pub dirty: bool,
    pub wrap: bool,
    pub mode: Mode,
    pub window: Option<Window>,
    pub prompt: Option<Prompt>,
    /// Selected row while the snippet menu (shift-d) is open.
    pub snippet_menu: Option<usize>,
    pub delete_marks: BTreeSet<usize>,
    pub dup: DupMarkers,
    pub config: WindowConfig,
    pub message: Option<String>,
    pub search_highlight: Option<(Pos, Pos)>,
    pub snippets: BTreeMap<String, String>,
    pub quit: bool,
    /// UI language for messages and labels.
    pub lang: Lang,
    /// Key that must be pressed again to discard unsaved changes.
    armed: Option<Key>,
    prev_armed: Option<Key>,
    goal_col: Option<usize>,
    /// Bumped on every document change; lets frontends invalidate caches.
    doc_version: u64,
    history: History,
    pending: Vec<Edit>,
    pending_cursor: Pos,
    last_motion: Option<Motion>,
    word_history: BTreeSet<String>,
    storage: Box<dyn Storage>,
}

fn motion_of(key: Key) -> Option<Motion> {
    Some(match key {
        Key::Char('h') | Key::Left => Motion::Left,
        Key::Char('j') | Key::Down => Motion::Down,
        Key::Char('k') | Key::Up => Motion::Up,
        Key::Char('l') | Key::Right => Motion::Right,
        Key::Char('0') => Motion::LineStart,
        Key::Char('-') => Motion::LineEnd,
        _ => return None,
    })
}

impl Editor {
    pub fn new(doc: Document, path: Option<String>, mut storage: Box<dyn Storage>) -> Self {
        let snippets = storage.load_snippets();
        Editor {
            doc,
            cursor: Pos::default(),
            path,
            dirty: false,
            wrap: true,
            mode: Mode::Navigate,
            window: None,
            prompt: None,
            snippet_menu: None,
            delete_marks: BTreeSet::new(),
            dup: DupMarkers::default(),
            config: WindowConfig::default(),
            message: None,
            search_highlight: None,
            snippets,
            quit: false,
            lang: Lang::default(),
            armed: None,
            prev_armed: None,
            goal_col: None,
            doc_version: 0,
            history: History::default(),
            pending: Vec::new(),
            pending_cursor: Pos::default(),
            last_motion: None,
            word_history: BTreeSet::new(),
            storage,
        }
    }

    pub fn ui_state(&self) -> UiState {
        if self.prompt.is_some() {
            UiState::Prompt
        } else if self.snippet_menu.is_some() {
            UiState::SnippetMenu
        } else if let Some(w) = &self.window {
            match w.phase {
                Phase::Active => UiState::WindowActive,
                Phase::Waiting => UiState::WindowWaiting,
                Phase::Searching => UiState::WindowSearching,
            }
        } else {
            match self.mode {
                Mode::Navigate => UiState::Navigate,
                Mode::Delete => UiState::Delete,
                Mode::Duplicate => UiState::Duplicate,
            }
        }
    }

    pub fn handle(&mut self, key: Key) {
        // The discard guard only stays armed for the immediately following key.
        self.prev_armed = self.armed.take();
        self.message = None;
        if key == Key::Ctrl('q') {
            if self.guard_discard(key, "quit", "종료") {
                self.quit = true;
            }
            return;
        }

        if self.prompt.is_some() {
            return self.on_prompt(key);
        }
        if self.snippet_menu.is_some() {
            return self.on_snippet_menu(key);
        }
        if let Some(phase) = self.window.as_ref().map(|w| w.phase) {
            return match phase {
                Phase::Active => self.on_active(key),
                Phase::Waiting => self.on_waiting(key),
                Phase::Searching => self.on_searching(key),
            };
        }
        match self.mode {
            Mode::Navigate => self.on_navigate(key),
            Mode::Delete => self.on_delete(key),
            Mode::Duplicate => self.on_duplicate(key),
        }
    }

    // ---------------------------------------------------------------- motion

    fn clamp(&self, p: Pos) -> Pos {
        let line = p.line.min(self.doc.line_count() - 1);
        let max = self.doc.line_len(line).saturating_sub(1);
        Pos::new(line, p.col.min(max))
    }

    fn do_motion(&mut self, m: Motion) {
        self.last_motion = Some(m);
        let last = self.doc.line_count() - 1;
        let mut p = self.cursor;
        match m {
            Motion::Up | Motion::Down => {
                let goal = self.goal_col.unwrap_or(p.col);
                p.line = if m == Motion::Up { p.line.saturating_sub(1) } else { (p.line + 1).min(last) };
                p.col = goal;
                self.cursor = self.clamp(p);
                self.goal_col = Some(goal);
                return;
            }
            Motion::Left => p.col = p.col.saturating_sub(1),
            Motion::Right => p.col += 1,
            Motion::LineStart => p.col = 0,
            Motion::LineEnd => p.col = usize::MAX,
        }
        self.goal_col = None;
        self.cursor = self.clamp(p);
    }

    // ------------------------------------------------------------- recording

    /// Changes whenever the document text changes (edits, undo/redo, open, new).
    pub fn doc_version(&self) -> u64 {
        self.doc_version
    }

    fn apply(&mut self, e: Edit) {
        e.apply(&mut self.doc);
        self.doc_version += 1;
        for m in &mut self.dup.cursors {
            *m = e.adjust(*m);
        }
        for l in [&mut self.dup.src, &mut self.dup.dst].into_iter().flatten() {
            *l = e.adjust(Pos::new(*l, 0)).line;
        }
        self.pending.push(e);
        self.dirty = true;
    }

    fn insert_text(&mut self, at: Pos, text: &str) -> Pos {
        if text.is_empty() {
            return at;
        }
        let end = Document::advance(at, text);
        self.apply(Edit::Insert { at, text: text.to_owned() });
        end
    }

    fn delete_range(&mut self, a: Pos, b: Pos) -> String {
        if a >= b {
            return String::new();
        }
        let text = self.doc.text_range(a, b);
        self.apply(Edit::Delete { at: a, text: text.clone() });
        text
    }

    fn delete_line(&mut self, l: usize) {
        let n = self.doc.line_count();
        if n == 1 {
            let end = self.doc.end_of(0);
            self.delete_range(Pos::new(0, 0), end);
        } else if l + 1 < n {
            self.delete_range(Pos::new(l, 0), Pos::new(l + 1, 0));
        } else {
            let (a, b) = (self.doc.end_of(l - 1), self.doc.end_of(l));
            self.delete_range(a, b);
        }
    }

    fn begin(&mut self) {
        self.pending.clear();
        self.pending_cursor = self.cursor;
    }

    fn commit(&mut self) {
        self.cursor = self.clamp(self.cursor);
        let edits = std::mem::take(&mut self.pending);
        self.history.push(Transaction {
            edits,
            cursor_before: self.pending_cursor,
            cursor_after: self.cursor,
        });
    }

    fn undo(&mut self) {
        match self.history.undo(&mut self.doc) {
            Some(p) => {
                self.cursor = self.clamp(p);
                self.dirty = true;
                self.doc_version += 1;
            }
            None => self.message = Some(self.lang.pick("Nothing to undo", "되돌릴 작업이 없습니다").into()),
        }
    }

    fn redo(&mut self) {
        match self.history.redo(&mut self.doc) {
            Some(p) => {
                self.cursor = self.clamp(p);
                self.dirty = true;
                self.doc_version += 1;
            }
            None => self.message = Some(self.lang.pick("Nothing to redo", "다시 실행할 작업이 없습니다").into()),
        }
    }

    // ----------------------------------------------------------------- modes

    fn on_navigate(&mut self, key: Key) {
        if let Some(m) = motion_of(key) {
            return self.do_motion(m);
        }
        match key {
            Key::Char('e') => {
                self.wrap = !self.wrap;
                self.message = Some(self.lang.pick(if self.wrap { "Line wrap on" } else { "Line wrap off" }, if self.wrap { "줄바꿈 켬" } else { "줄바꿈 끔" }).into());
            }
            Key::Char('r') => self.open_prompt(PromptKind::Repeat, self.lang.pick("Repeat count", "반복 횟수"), ""),
            Key::Char('u') => self.undo(),
            Key::Char('U') => self.redo(),
            Key::Char('O' | 'N' | 'Q') => self.file_command(key),
            Key::Char('w') => self.open_window(false),
            Key::Char('d') => {
                self.delete_marks.clear();
                self.mode = Mode::Delete;
            }
            Key::Char('m') => {
                self.dup = DupMarkers::default();
                self.mode = Mode::Duplicate;
            }
            _ => {}
        }
    }

    fn on_delete(&mut self, key: Key) {
        if let Some(m) = motion_of(key) {
            return self.do_motion(m);
        }
        match key {
            Key::Char('x') | Key::Char('d') => {
                let l = self.cursor.line;
                if !self.delete_marks.remove(&l) {
                    self.delete_marks.insert(l);
                }
            }
            Key::Enter => {
                if self.delete_marks.is_empty() {
                    self.message = Some(self.lang.pick("No lines are marked", "표시된 줄이 없습니다").into());
                    return;
                }
                self.begin();
                let marks: Vec<usize> = self.delete_marks.iter().rev().copied().collect();
                for l in marks {
                    self.delete_line(l);
                }
                self.commit();
                self.delete_marks.clear();
                self.mode = Mode::Navigate;
            }
            Key::Char('q') | Key::Esc => {
                self.delete_marks.clear();
                self.mode = Mode::Navigate;
            }
            _ => {}
        }
    }

    fn on_duplicate(&mut self, key: Key) {
        if let Some(m) = motion_of(key) {
            return self.do_motion(m);
        }
        match key {
            Key::Char('r') => {
                let c = self.cursor;
                if let Some(i) = self.dup.cursors.iter().position(|&p| p == c) {
                    self.dup.cursors.remove(i);
                } else {
                    self.dup.cursors.push(c);
                }
            }
            Key::Char('s') => self.dup.src = Some(self.cursor.line),
            Key::Char('d') => self.dup.dst = Some(self.cursor.line),
            Key::Char('w') => {
                if self.duplicate_targets().is_empty() {
                    self.message = Some(self.lang.pick("Place a marker before opening a window", "마커가 없어 창 모드로 진입할 수 없습니다").into());
                } else {
                    self.open_window(true);
                }
            }
            Key::Char('q') | Key::Esc => {
                self.dup = DupMarkers::default();
                self.mode = Mode::Navigate;
            }
            _ => {}
        }
    }

    /// All marker positions, deduplicated and sorted.
    pub fn duplicate_targets(&self) -> Vec<Pos> {
        let n = self.doc.line_count();
        let mut v = self.dup.cursors.clone();
        match (self.dup.src, self.dup.dst) {
            (Some(a), Some(b)) => v.extend((a.min(b)..=a.max(b)).map(|l| Pos::new(l, 0))),
            (Some(a), None) | (None, Some(a)) => v.push(Pos::new(a, 0)),
            (None, None) => {}
        }
        v.retain(|p| p.line < n);
        v.sort();
        v.dedup();
        v
    }

    /// Target lines for line-wise commands, deduplicated, bottom first.
    fn target_lines_desc(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.duplicate_targets().iter().map(|p| p.line).collect();
        v.dedup();
        v.reverse();
        v
    }

    // ---------------------------------------------------------------- window

    fn open_window(&mut self, from_duplicate: bool) {
        self.window = Some(Window::new(from_duplicate));
        self.begin();
    }

    fn win(&mut self) -> &mut Window {
        self.window.as_mut().expect("window open")
    }

    fn finish_window(&mut self) {
        self.window = None;
        self.search_highlight = None;
        self.commit();
    }

    fn refresh_completion(&mut self) {
        let items = {
            let w = self.window.as_ref().expect("window open");
            let (_, prefix) = w.prefix();
            if prefix.is_empty() {
                Vec::new()
            } else {
                let mut set = BTreeSet::new();
                let doc_words = self.doc.lines().iter().flat_map(|l| words(l));
                let win_words = w.lines.iter().flat_map(|l| words(l));
                let hist = self.word_history.iter().map(String::as_str);
                for cand in doc_words.chain(win_words).chain(hist) {
                    if cand.len() > prefix.len() && cand.starts_with(prefix.as_str()) {
                        set.insert(cand.to_owned());
                    }
                }
                set.into_iter().take(MAX_COMPLETIONS).collect()
            }
        };
        self.win().completion = Completion { items, selected: None };
    }

    fn enter_waiting(&mut self, drop_current_line: bool) {
        let w = self.win();
        if drop_current_line {
            if w.lines.len() > 1 {
                w.lines.remove(w.cur.line);
                let l = w.cur.line.min(w.lines.len() - 1);
                w.cur = Pos::new(l, glen(&w.lines[l]));
            } else {
                w.lines[0].clear();
                w.cur = Pos::default();
            }
        }
        w.phase = Phase::Waiting;
        w.completion = Completion::default();
        let found: Vec<String> = w.lines.iter().flat_map(|l| words(l)).map(str::to_owned).collect();
        self.word_history.extend(found);
    }

    fn on_active(&mut self, key: Key) {
        let escape = self.config.escape.clone();
        let w = self.win();
        let on_escape_line = w.lines[w.cur.line] == escape;
        let n = w.completion.items.len();
        match key {
            Key::Char(c) => {
                w.insert_char(c);
                self.refresh_completion();
            }
            Key::Enter => {
                if w.completion.selected.is_none() && on_escape_line {
                    // Escape pattern wins over completion while nothing is selected.
                    self.enter_waiting(true);
                } else if n > 0 {
                    w.completion.selected = Some(w.completion.selected.map_or(0, |i| (i + 1) % n));
                } else {
                    w.newline();
                }
            }
            Key::ForceNewline => {
                if on_escape_line {
                    self.enter_waiting(true);
                } else {
                    w.newline();
                    w.completion = Completion::default();
                }
            }
            Key::Tab => {
                if n > 0 {
                    w.completion.selected = Some(w.completion.selected.map_or(n - 1, |i| (i + n - 1) % n));
                }
            }
            Key::Backspace => match w.completion.selected {
                Some(i) => {
                    let word = w.completion.items[i].clone();
                    w.accept(&word);
                    w.completion = Completion::default();
                }
                None => {
                    w.backspace();
                    self.refresh_completion();
                }
            },
            Key::Esc => {
                if n > 0 {
                    w.completion = Completion::default();
                } else {
                    self.enter_waiting(false);
                }
            }
            _ => {
                w.mv(key);
                w.completion = Completion::default();
            }
        }
    }

    fn on_waiting(&mut self, key: Key) {
        let from_dup = self.window.as_ref().is_some_and(|w| w.from_duplicate);
        match key {
            Key::Char('i') => {
                let text = self.win().text();
                if from_dup {
                    for t in self.duplicate_targets().into_iter().rev() {
                        self.insert_text(t, &text);
                    }
                } else {
                    self.cursor = self.insert_text(self.cursor, &text);
                }
                self.finish_window();
            }
            Key::Char('a') => {
                let text = self.win().text();
                if from_dup {
                    for l in self.target_lines_desc() {
                        let at = self.doc.end_of(l);
                        self.insert_text(at, &text);
                    }
                } else {
                    let at = self.doc.end_of(self.cursor.line);
                    self.cursor = self.insert_text(at, &text);
                }
                self.finish_window();
            }
            Key::Char('f') => {
                if from_dup {
                    self.message = Some(self.lang.pick("Search is not available in a duplicate-mode window", "복제 모드 창에서는 검색을 쓸 수 없습니다").into());
                } else {
                    self.win().phase = Phase::Searching;
                    self.search_next();
                }
            }
            Key::Char('r') => self.take_line(from_dup),
            Key::Char('b') => self.open_prompt(PromptKind::TakeChars, self.lang.pick("Characters to take (K)", "가져올 글자 수 K"), ""),
            Key::Char('d') => {
                if from_dup {
                    for l in self.target_lines_desc() {
                        if self.doc.line_len(l) == 0 {
                            self.delete_line(l);
                        }
                    }
                } else if self.doc.line_len(self.cursor.line) == 0 {
                    self.delete_line(self.cursor.line);
                }
                self.finish_window();
            }
            Key::Char('s') => self.open_prompt(PromptKind::SnippetSave, self.lang.pick("Snippet name (save)", "스니펫 이름 (저장)"), ""),
            Key::Char('l') => self.open_prompt(PromptKind::SnippetLoad, self.lang.pick("Snippet name (replace)", "스니펫 이름 (대체)"), ""),
            Key::Char('p') => self.open_prompt(PromptKind::SnippetAppend, self.lang.pick("Snippet name (append)", "스니펫 이름 (덧붙임)"), ""),
            Key::Char('e') => self.win().phase = Phase::Active,
            Key::Char('c') => {
                let size = format!("{}x{}", self.config.width, self.config.height);
                self.open_prompt(PromptKind::WindowSize, self.lang.pick("Window size (WxH)", "창 크기 (가로x세로)"), &size);
            }
            Key::Char('D') => self.snippet_menu = Some(0),
            Key::Char('O' | 'N' | 'Q') => self.file_command(key),
            Key::Char('S') => {
                let name = self
                    .path
                    .as_deref()
                    .and_then(|p| Path::new(p).file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.open_prompt(PromptKind::SaveName, self.lang.pick("File name", "파일 이름"), &name);
            }
            _ => {}
        }
    }

    fn take_line(&mut self, from_dup: bool) {
        if from_dup {
            for l in self.target_lines_desc() {
                let end = self.doc.end_of(l);
                self.delete_range(Pos::new(l, 0), end);
            }
            return;
        }
        let l = self.cursor.line;
        let end = self.doc.end_of(l);
        let text = self.delete_range(Pos::new(l, 0), end);
        self.cursor = self.clamp(self.cursor);
        let w = self.win();
        if w.is_blank() {
            w.lines[0] = text;
        } else {
            w.lines.push(text);
        }
        w.cur_to_end();
    }

    fn take_chars(&mut self, k: usize) {
        let from_dup = self.window.as_ref().is_some_and(|w| w.from_duplicate);
        if from_dup {
            // Per-target ranges, merged where they overlap on a line.
            let mut ranges: Vec<(usize, usize, usize)> = Vec::new();
            for t in self.duplicate_targets() {
                let end = (t.col + k).min(self.doc.line_len(t.line));
                let overlaps = matches!(ranges.last(), Some(&(l, _, e)) if l == t.line && t.col <= e);
                if overlaps {
                    let last = ranges.last_mut().expect("checked");
                    last.2 = last.2.max(end);
                } else {
                    ranges.push((t.line, t.col, end));
                }
            }
            for (l, a, b) in ranges.into_iter().rev() {
                self.delete_range(Pos::new(l, a), Pos::new(l, b));
            }
            return;
        }
        let a = self.cursor;
        let b = Pos::new(a.line, (a.col + k).min(self.doc.line_len(a.line)));
        let text = self.delete_range(a, b);
        self.cursor = self.clamp(self.cursor);
        let w = self.win();
        let last = w.lines.len() - 1;
        w.lines[last].push_str(&text);
        w.cur_to_end();
    }

    fn on_searching(&mut self, key: Key) {
        match key {
            Key::Char('f') => self.search_next(),
            Key::Char('F') | Key::Esc => {
                let w = self.win();
                w.phase = Phase::Waiting;
                w.search = None;
                self.search_highlight = None;
            }
            _ => {
                if let Some(m) = motion_of(key) {
                    self.do_motion(m);
                    self.win().search = None;
                    self.search_highlight = None;
                }
            }
        }
    }

    /// First word starting at or after `p`.
    fn next_word_from(&self, p: Pos) -> Option<(Pos, Pos, String)> {
        (p.line..self.doc.line_count()).find_map(|l| {
            word_spans(self.doc.line(l))
                .into_iter()
                .find(|(s, _, _)| l > p.line || *s >= p.col)
                .map(|(s, e, w)| (Pos::new(l, s), Pos::new(l, e), w.to_owned()))
        })
    }

    /// First occurrence of `word` starting strictly after `p`.
    fn find_word_after(&self, p: Pos, word: &str) -> Option<(Pos, Pos)> {
        (p.line..self.doc.line_count()).find_map(|l| {
            word_spans(self.doc.line(l))
                .into_iter()
                .find(|(s, _, w)| (l > p.line || *s > p.col) && *w == word)
                .map(|(s, e, _)| (Pos::new(l, s), Pos::new(l, e)))
        })
    }

    fn search_next(&mut self) {
        let (pattern, state) = {
            let w = self.window.as_ref().expect("window open");
            let pattern: Vec<String> = words(&w.text()).map(str::to_owned).collect();
            (pattern, w.search.clone())
        };
        if pattern.is_empty() {
            self.message = Some(self.lang.pick("The window has no words to search for", "창에 검색할 단어가 없습니다").into());
            return;
        }
        let found = match state {
            Some(st) => {
                let chained = (st.matched < pattern.len())
                    .then(|| self.next_word_from(st.end))
                    .flatten()
                    .filter(|(_, _, w)| *w == pattern[st.matched]);
                match chained {
                    Some((s, e, _)) => Some((st.matched + 1, st.phrase_start, s, e)),
                    None => self.find_word_after(st.start, &pattern[0]).map(|(s, e)| (1, s, s, e)),
                }
            }
            None => self.find_word_after(self.cursor, &pattern[0]).map(|(s, e)| (1, s, s, e)),
        };
        match found {
            Some((matched, phrase_start, start, end)) => {
                self.cursor = start;
                self.search_highlight = Some((phrase_start, end));
                self.message = Some(self.lang.pick(format!("Matched {matched}/{} words", pattern.len()), format!("일치 {matched}/{} 단어", pattern.len())));
                self.win().search = Some(SearchState { matched, phrase_start, start, end });
            }
            None => self.message = Some(self.lang.pick("No more matches (search does not wrap)", "더 찾을 수 없습니다 (처음으로 돌아가지 않음)").into()),
        }
    }

    // ---------------------------------------------------------------- prompt

    fn open_prompt(&mut self, kind: PromptKind, label: &str, input: &str) {
        self.prompt = Some(Prompt { kind, label: label.into(), input: input.into() });
    }

    fn on_prompt(&mut self, key: Key) {
        let p = self.prompt.as_mut().expect("prompt open");
        match key {
            Key::Char(c) => p.input.push(c),
            Key::Backspace => {
                p.input.pop();
            }
            Key::Esc => self.prompt = None,
            Key::Enter | Key::ForceNewline => {
                let p = self.prompt.take().expect("prompt open");
                self.submit_prompt(p.kind, p.input);
            }
            _ => {}
        }
    }

    fn submit_prompt(&mut self, kind: PromptKind, raw: String) {
        let s = raw.trim().to_owned();
        let replace_window = kind == PromptKind::SnippetLoad;
        match kind {
            PromptKind::Repeat => {
                let n = if s.is_empty() { Some(1) } else { s.parse::<usize>().ok() };
                match (n, self.last_motion) {
                    (None, _) => self.message = Some(self.lang.pick("The count must be a number", "횟수는 숫자여야 합니다").into()),
                    (_, None) => self.message = Some(self.lang.pick("No navigation to repeat yet", "반복할 내비게이션 동작이 없습니다").into()),
                    (Some(n), Some(m)) => {
                        for _ in 0..n.min(MAX_REPEAT) {
                            let before = self.cursor;
                            self.do_motion(m);
                            if self.cursor == before {
                                break;
                            }
                        }
                    }
                }
            }
            PromptKind::TakeChars => match s.parse::<usize>() {
                Ok(k) if k > 0 => self.take_chars(k),
                _ => self.message = Some(self.lang.pick("K must be a number of at least 1", "K는 1 이상의 숫자여야 합니다").into()),
            },
            PromptKind::SnippetSave => {
                if s.is_empty() {
                    self.message = Some(self.lang.pick("The name is empty", "이름이 비어 있습니다").into());
                    return;
                }
                let text = self.win().text();
                self.snippets.insert(s.clone(), text);
                self.persist_snippets(self.lang.pick(format!("Snippet '{s}' saved"), format!("스니펫 '{s}' 저장됨")));
            }
            PromptKind::SnippetLoad | PromptKind::SnippetAppend => match self.snippets.get(&s).cloned() {
                Some(text) => {
                    let w = self.win();
                    if replace_window {
                        w.set_text(&text);
                    } else {
                        w.append_lines(&text);
                    }
                }
                None => self.message = Some(self.lang.pick(format!("No snippet named '{s}'"), format!("스니펫 '{s}'이(가) 없습니다"))),
            },
            PromptKind::SaveName => {
                if s.is_empty() {
                    self.message = Some(self.lang.pick("The file name is empty", "파일 이름이 비어 있습니다").into());
                    return;
                }
                let current = self.path.clone();
                let same = current
                    .as_deref()
                    .and_then(|p| Path::new(p).file_name())
                    .is_some_and(|n| n.to_string_lossy() == s);
                match current {
                    Some(p) if same => self.save_to(p),
                    _ => {
                        let dir = current
                            .as_deref()
                            .and_then(|p| Path::new(p).parent())
                            .map(|d| d.to_string_lossy().into_owned())
                            .filter(|d| !d.is_empty())
                            .unwrap_or_else(|| ".".into());
                        self.open_prompt(PromptKind::SaveDir { name: s }, self.lang.pick("Directory to save in", "저장할 경로 (디렉터리)"), &dir);
                    }
                }
            }
            PromptKind::SaveDir { name } => {
                let dir = if s.is_empty() { "." } else { s.as_str() };
                let full = Path::new(dir).join(&name).to_string_lossy().into_owned();
                self.save_to(full);
            }
            PromptKind::WindowSize => {
                let parsed = s.split_once(['x', 'X', '*']).and_then(|(w, h)| {
                    Some((w.trim().parse::<u16>().ok()?, h.trim().parse::<u16>().ok()?))
                });
                match parsed {
                    Some((w, h)) if (4..=500).contains(&w) && (1..=200).contains(&h) => {
                        self.config.width = w;
                        self.config.height = h;
                        let esc = self.config.escape.clone();
                        self.open_prompt(PromptKind::WindowEscape, self.lang.pick("Escape pattern", "이스케이프 패턴"), &esc);
                    }
                    _ => self.message = Some(self.lang.pick("Format: WxH (e.g. 40x8)", "형식: 가로x세로 (예: 40x8)").into()),
                }
            }
            PromptKind::OpenPath => {
                if s.is_empty() {
                    self.message = Some(self.lang.pick("The path is empty", "경로가 비어 있습니다").into());
                    return;
                }
                match self.storage.read_file(&s) {
                    Ok(text) => {
                        self.load_document(Document::parse(&text), Some(s.clone()));
                        self.message = Some(self.lang.pick(format!("Opened {s}"), format!("열림: {s}")));
                    }
                    Err(e) => self.message = Some(self.lang.pick(format!("Could not open {s}: {e}"), format!("열기 실패: {s}: {e}"))),
                }
            }
            PromptKind::WindowEscape => {
                if raw.is_empty() {
                    self.message = Some(self.lang.pick("The escape pattern cannot be empty", "이스케이프 패턴은 비어 있을 수 없습니다").into());
                } else {
                    self.config.escape = raw;
                }
            }
        }
    }

    /// True when it is fine to drop unsaved changes now; otherwise arms `key`
    /// so that pressing it once more goes ahead.
    fn guard_discard(&mut self, key: Key, what_en: &str, what_ko: &str) -> bool {
        if !self.dirty || self.prev_armed == Some(key) {
            return true;
        }
        self.armed = Some(key);
        self.message = Some(self.lang.pick(
            format!("Unsaved changes. Press again to {what_en}."),
            format!("저장하지 않은 변경이 있습니다. {what_ko}하려면 한 번 더 누르세요"),
        ));
        false
    }

    /// shift-o (open), shift-n (new scratch buffer), shift-q (quit).
    fn file_command(&mut self, key: Key) {
        match key {
            Key::Char('Q') if self.guard_discard(key, "quit", "종료") => self.quit = true,
            Key::Char('N') if self.guard_discard(key, "start a new file", "새 파일을 시작") => {
                self.load_document(Document::default(), None);
                self.message = Some(self.lang.pick("New scratch buffer", "새 스크래치 버퍼").into());
            }
            Key::Char('O') if self.guard_discard(key, "open another file", "다른 파일을 열") => {
                let dir = self
                    .path
                    .as_deref()
                    .and_then(|p| Path::new(p).parent())
                    .map(|d| d.to_string_lossy().into_owned())
                    .filter(|d| !d.is_empty())
                    .map(|d| format!("{d}{}", std::path::MAIN_SEPARATOR))
                    .unwrap_or_default();
                self.open_prompt(PromptKind::OpenPath, self.lang.pick("File path to open", "열 파일 경로"), &dir);
            }
            _ => {}
        }
    }

    /// Replace the whole editing session with `doc`.
    fn load_document(&mut self, doc: Document, path: Option<String>) {
        self.doc = doc;
        self.path = path;
        self.cursor = Pos::default();
        self.dirty = false;
        self.mode = Mode::Navigate;
        self.window = None;
        self.prompt = None;
        self.snippet_menu = None;
        self.delete_marks.clear();
        self.dup = DupMarkers::default();
        self.search_highlight = None;
        self.goal_col = None;
        self.history = History::default();
        self.pending.clear();
        self.doc_version += 1;
    }

    fn persist_snippets(&mut self, ok: String) {
        self.message = Some(match self.storage.save_snippets(&self.snippets) {
            Ok(()) => ok,
            Err(e) => self.lang.pick(format!("Could not save snippets: {e}"), format!("스니펫 저장 실패: {e}")),
        });
    }

    fn save_to(&mut self, path: String) {
        let contents = self.doc.serialize();
        match self.storage.write_file(&path, &contents) {
            Ok(()) => {
                self.message = Some(self.lang.pick(format!("Saved {path}"), format!("저장됨: {path}")));
                self.path = Some(path);
                self.dirty = false;
            }
            Err(e) => self.message = Some(self.lang.pick(format!("Could not save: {e}"), format!("저장 실패: {e}"))),
        }
    }

    fn on_snippet_menu(&mut self, key: Key) {
        let n = self.snippets.len();
        let sel = self.snippet_menu.unwrap_or(0);
        match key {
            Key::Char('j') | Key::Down => self.snippet_menu = Some((sel + 1).min(n.saturating_sub(1))),
            Key::Char('k') | Key::Up => self.snippet_menu = Some(sel.saturating_sub(1)),
            Key::Char('x') => {
                if let Some(name) = self.snippets.keys().nth(sel).cloned() {
                    self.snippets.remove(&name);
                    self.snippet_menu = Some(sel.min(self.snippets.len().saturating_sub(1)));
                    self.persist_snippets(self.lang.pick(format!("Snippet '{name}' deleted"), format!("스니펫 '{name}' 삭제됨")));
                }
            }
            Key::Char('q') | Key::Esc => self.snippet_menu = None,
            _ => {}
        }
    }

    // ------------------------------------------------------------ button bar

    /// Keybindings usable in the current state, for the button bar.
    pub fn bar_items(&self) -> Vec<BarItem> {
        const fn k(label: &'static str, key: Key) -> BarItem {
            BarItem { label, action: BarAction::Key(key), enabled: true }
        }
        let nav = [
            k("h", Key::Char('h')),
            k("j", Key::Char('j')),
            k("k", Key::Char('k')),
            k("l", Key::Char('l')),
            k("0", Key::Char('0')),
            k("-", Key::Char('-')),
        ];
        let mut v: Vec<BarItem> = match self.ui_state() {
            UiState::Navigate => vec![
                k("w", Key::Char('w')),
                k("e", Key::Char('e')),
                k("r", Key::Char('r')),
                k("d", Key::Char('d')),
                k("m", Key::Char('m')),
                k("u", Key::Char('u')),
                k("shift-u", Key::Char('U')),
                k("shift-o", Key::Char('O')),
                k("shift-n", Key::Char('N')),
                k("shift-q", Key::Char('Q')),
            ],
            UiState::WindowWaiting => {
                let from_dup = self.window.as_ref().is_some_and(|w| w.from_duplicate);
                let mut f = k("f", Key::Char('f'));
                f.enabled = !from_dup;
                vec![
                    k("i", Key::Char('i')),
                    k("a", Key::Char('a')),
                    f,
                    k("r", Key::Char('r')),
                    k("b", Key::Char('b')),
                    k("d", Key::Char('d')),
                    k("s", Key::Char('s')),
                    k("p", Key::Char('p')),
                    k("e", Key::Char('e')),
                    k("c", Key::Char('c')),
                    k("l", Key::Char('l')),
                    // Only the shifted forms are bound, so these buttons send them
                    // directly; plain q/n/o keys stay unbound to avoid accidents.
                    k("q", Key::Char('Q')),
                    k("n", Key::Char('N')),
                    k("o", Key::Char('O')),
                    BarItem { label: "shift", action: BarAction::ShiftLatch, enabled: true },
                ]
            }
            UiState::WindowSearching => vec![k("f", Key::Char('f')), k("shift-f", Key::Char('F'))],
            UiState::WindowActive | UiState::Prompt => vec![
                BarItem { label: self.lang.pick("key/text", "키코드/텍스트필드"), action: BarAction::InputModeToggle, enabled: false },
                k("tab", Key::Tab),
                k("enter", Key::Enter),
                k("mod-enter", Key::ForceNewline),
                k("backspace", Key::Backspace),
                k("esc", Key::Esc),
                k("←", Key::Left),
                k("↓", Key::Down),
                k("↑", Key::Up),
                k("→", Key::Right),
                k("ctrl-a", Key::Ctrl('a')),
                k("ctrl-e", Key::Ctrl('e')),
            ],
            UiState::Delete => vec![
                k("x", Key::Char('x')),
                k("d", Key::Char('d')),
                k("q", Key::Char('q')),
                k("enter", Key::Enter),
            ],
            UiState::Duplicate => {
                let mut w = k("w", Key::Char('w'));
                w.enabled = !self.duplicate_targets().is_empty();
                vec![
                    k("r", Key::Char('r')),
                    k("s", Key::Char('s')),
                    k("d", Key::Char('d')),
                    w,
                    k("q", Key::Char('q')),
                ]
            }
            UiState::SnippetMenu => vec![
                k("j", Key::Char('j')),
                k("k", Key::Char('k')),
                k(self.lang.pick("x delete", "x 삭제"), Key::Char('x')),
                k("q", Key::Char('q')),
            ],
        };
        if matches!(
            self.ui_state(),
            UiState::Navigate | UiState::Delete | UiState::Duplicate | UiState::WindowSearching
        ) {
            v.extend(nav);
        }
        v
    }
}
