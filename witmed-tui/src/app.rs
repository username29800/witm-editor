//! Frontend state: button-bar placement/paging, one-shot shift, scroll offsets
//! and the mapping from terminal events to core keys.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use witmed_core::syntax::{Highlighter, SyntaxSet};
use witmed_core::{BarAction, Editor, Key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarPos {
    Top,
    Bottom,
    Right,
    Left,
}

impl BarPos {
    /// Cycle order from the spec: top → bottom → right → left.
    pub fn next(self) -> Self {
        match self {
            BarPos::Top => BarPos::Bottom,
            BarPos::Bottom => BarPos::Right,
            BarPos::Right => BarPos::Left,
            BarPos::Left => BarPos::Top,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Hit {
    Action { action: BarAction, enabled: bool },
    PrevPage,
    NextPage,
    CyclePos,
}

pub struct App {
    pub ed: Editor,
    pub bar_pos: BarPos,
    pub bar_page: usize,
    /// One-shot shift latch from the bar; cleared after the next input.
    pub shift: bool,
    pub top: usize,
    pub hcol: usize,
    pub win_top: usize,
    pub win_hcol: usize,
    /// Clickable regions from the last frame.
    pub hits: Vec<(Rect, Hit)>,
    pub syntaxes: SyntaxSet,
    /// Highlighter for the current file, chosen by its path.
    pub highlighter: Option<Highlighter>,
    /// Path the highlighter was chosen for (`None` until the first choice).
    highlighted_path: Option<Option<String>>,
}

impl App {
    #[cfg(test)]
    pub fn new(ed: Editor) -> Self {
        App::with_syntaxes(ed, SyntaxSet::builtin())
    }

    pub fn with_syntaxes(ed: Editor, syntaxes: SyntaxSet) -> Self {
        App {
            ed,
            bar_pos: BarPos::Top,
            bar_page: 0,
            shift: false,
            top: 0,
            hcol: 0,
            win_top: 0,
            win_hcol: 0,
            hits: Vec::new(),
            syntaxes,
            highlighter: None,
            highlighted_path: None,
        }
    }

    /// Pick the syntax again when the file path changed (open, new, save as).
    pub fn refresh_syntax(&mut self) {
        if self.highlighted_path.as_ref() == Some(&self.ed.path) {
            return;
        }
        self.highlighter = self.ed.path.as_deref().and_then(|p| self.syntaxes.for_path(p)).map(Highlighter::new);
        self.highlighted_path = Some(self.ed.path.clone());
    }

    pub fn key(&mut self, key: Key) {
        let key = if std::mem::take(&mut self.shift) { shifted(key) } else { key };
        self.ed.handle(key);
    }

    pub fn click(&mut self, x: u16, y: u16) {
        let hit = self
            .hits
            .iter()
            .find(|(r, _)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
            .map(|(_, h)| *h);
        match hit {
            Some(Hit::Action { action: BarAction::Key(k), enabled: true }) => self.key(k),
            Some(Hit::Action { action: BarAction::ShiftLatch, .. }) => self.shift = !self.shift,
            Some(Hit::Action { action: BarAction::InputModeToggle, .. }) => {
                let lang = self.ed.lang;
                self.ed.message = Some(
                    lang.pick(
                        "Text-field mode needs a GUI or web frontend",
                        "텍스트 필드 모드는 GUI/웹 환경에서만 지원됩니다",
                    )
                    .into(),
                );
            }
            Some(Hit::PrevPage) => self.bar_page = self.bar_page.saturating_sub(1),
            Some(Hit::NextPage) => self.bar_page += 1,
            Some(Hit::CyclePos) => {
                self.bar_pos = self.bar_pos.next();
                self.bar_page = 0;
            }
            _ => {}
        }
    }
}

fn shifted(key: Key) -> Key {
    match key {
        Key::Char(c) => Key::Char(c.to_ascii_uppercase()),
        Key::Enter => Key::ForceNewline,
        other => other,
    }
}

/// Map a terminal key event to a core key. Only presses (and repeats) count:
/// Windows also reports key releases.
pub fn map_key(ev: KeyEvent) -> Option<Key> {
    if !matches!(ev.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return None;
    }
    let m = ev.modifiers;
    let any_mod = KeyModifiers::SHIFT
        | KeyModifiers::CONTROL
        | KeyModifiers::ALT
        | KeyModifiers::SUPER
        | KeyModifiers::META
        | KeyModifiers::HYPER;
    Some(match ev.code {
        KeyCode::Enter if m.intersects(any_mod) => Key::ForceNewline,
        KeyCode::Enter => Key::Enter,
        // Ctrl+J is LF; many terminals send it for Ctrl+Enter.
        KeyCode::Char('j') | KeyCode::Char('J') if m.contains(KeyModifiers::CONTROL) => Key::ForceNewline,
        KeyCode::Char(c) if m.contains(KeyModifiers::CONTROL) && !m.contains(KeyModifiers::ALT) => {
            Key::Ctrl(c.to_ascii_lowercase())
        }
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Tab | KeyCode::BackTab => Key::Tab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Esc => Key::Esc,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        _ => return None,
    })
}
