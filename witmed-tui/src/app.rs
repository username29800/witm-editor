//! Terminal application state and event loop.

use std::io;

use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::DefaultTerminal;
use witmed_core::syntax::{Highlighter, SyntaxSet};
use witmed_core::{Editor, Key};

use crate::render;

/// Where the button bar sits. Pressing its position button cycles
/// top → bottom → right → left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarPos {
    Top,
    Bottom,
    Right,
    Left,
}

impl BarPos {
    pub fn next(self) -> BarPos {
        match self {
            BarPos::Top => BarPos::Bottom,
            BarPos::Bottom => BarPos::Right,
            BarPos::Right => BarPos::Left,
            BarPos::Left => BarPos::Top,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Key(Key),
    BarPrev,
    BarNext,
    BarMove,
}

pub struct App {
    pub ed: Editor,
    pub syntaxes: SyntaxSet,
    pub syntax: Option<usize>,
    syntax_key: Option<(Option<String>, u64)>,
    pub hl: Highlighter,
    pub bar_pos: BarPos,
    pub bar_page: usize,
    pub bar_pages: usize,
    /// First document line on screen.
    pub top: usize,
    /// Horizontal scroll in cells when wrapping is off.
    pub hscroll: usize,
    /// Clickable areas of the last frame.
    pub hits: Vec<(Rect, Action)>,
}

impl App {
    pub fn new(ed: Editor, syntaxes: SyntaxSet) -> Self {
        App {
            ed,
            syntaxes,
            syntax: None,
            syntax_key: None,
            hl: Highlighter::default(),
            bar_pos: BarPos::Top,
            bar_page: 0,
            bar_pages: 1,
            top: 0,
            hscroll: 0,
            hits: Vec::new(),
        }
    }

    /// Picks the syntax again when the file or its first line may have changed.
    pub fn refresh_syntax(&mut self) {
        let key = (self.ed.path().map(str::to_string), self.ed.version());
        if self.syntax_key.as_ref() != Some(&key) {
            self.syntax = self.syntaxes.detect(self.ed.path(), self.ed.doc().line(0));
            self.syntax_key = Some(key);
        }
    }

    pub fn syntax_name(&self) -> Option<&str> {
        self.syntax.and_then(|i| self.syntaxes.get(i)).map(|s| s.name.as_str())
    }

    pub fn act(&mut self, a: Action) {
        match a {
            Action::Key(k) => {
                let before = self.ed.bar_items();
                self.ed.handle(k);
                if self.ed.bar_items().iter().map(|b| &b.key).ne(before.iter().map(|b| &b.key)) {
                    self.bar_page = 0;
                }
            }
            Action::BarPrev => self.bar_page = self.bar_page.saturating_sub(1),
            Action::BarNext => self.bar_page = (self.bar_page + 1).min(self.bar_pages.saturating_sub(1)),
            Action::BarMove => {
                self.bar_pos = self.bar_pos.next();
                self.bar_page = 0;
            }
        }
    }

    pub fn run(&mut self, term: &mut DefaultTerminal) -> io::Result<()> {
        while !self.ed.quit {
            self.refresh_syntax();
            term.draw(|f| render::draw(f, self))?;
            match event::read()? {
                Event::Key(k) => {
                    if let Some(a) = map_key(k) {
                        self.act(a);
                    }
                }
                Event::Mouse(m) => {
                    if let MouseEventKind::Down(MouseButton::Left) = m.kind {
                        let hit = self.hits.iter().find(|(r, _)| {
                            m.column >= r.x && m.column < r.x + r.width && m.row >= r.y && m.row < r.y + r.height
                        });
                        if let Some((_, a)) = hit {
                            self.act(*a);
                        }
                    }
                }
                Event::Paste(s) => {
                    for c in s.chars() {
                        match c {
                            '\r' => {}
                            '\n' => self.act(Action::Key(Key::ForceNewline)),
                            '\t' => self.act(Action::Key(Key::Tab)),
                            c => self.act(Action::Key(Key::Char(c))),
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// Translates a terminal key event. Enter with any modifier (and Ctrl+J,
/// which some terminals send for Ctrl+Enter) is the completion-skipping
/// newline.
pub fn map_key(k: KeyEvent) -> Option<Action> {
    if k.kind == KeyEventKind::Release {
        return None;
    }
    let m = k.modifiers;
    let ctrl = m.contains(KeyModifiers::CONTROL);
    let key = match k.code {
        KeyCode::Enter => {
            let mods = KeyModifiers::SHIFT
                | KeyModifiers::CONTROL
                | KeyModifiers::ALT
                | KeyModifiers::SUPER
                | KeyModifiers::META
                | KeyModifiers::HYPER;
            if m.intersects(mods) {
                Key::ForceNewline
            } else {
                Key::Enter
            }
        }
        KeyCode::Char('j' | 'J') if ctrl => Key::ForceNewline,
        KeyCode::Char(c) if ctrl => Key::Ctrl(c.to_ascii_lowercase()),
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Esc => Key::Esc,
        KeyCode::Tab | KeyCode::BackTab => Key::Tab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::F(2) => Key::InputModeToggle,
        KeyCode::F(6) => return Some(Action::BarMove),
        KeyCode::F(7) => return Some(Action::BarPrev),
        KeyCode::F(8) => return Some(Action::BarNext),
        _ => return None,
    };
    Some(Action::Key(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(code: KeyCode, m: KeyModifiers) -> Option<Action> {
        map_key(KeyEvent::new(code, m))
    }

    #[test]
    fn modified_enter_is_forced_newline() {
        assert_eq!(ev(KeyCode::Enter, KeyModifiers::NONE), Some(Action::Key(Key::Enter)));
        for m in [KeyModifiers::SHIFT, KeyModifiers::CONTROL, KeyModifiers::ALT, KeyModifiers::SUPER] {
            assert_eq!(ev(KeyCode::Enter, m), Some(Action::Key(Key::ForceNewline)));
        }
        assert_eq!(ev(KeyCode::Char('j'), KeyModifiers::CONTROL), Some(Action::Key(Key::ForceNewline)));
        assert_eq!(ev(KeyCode::Char('P'), KeyModifiers::CONTROL), Some(Action::Key(Key::Ctrl('p'))));
        assert_eq!(ev(KeyCode::Char('O'), KeyModifiers::SHIFT), Some(Action::Key(Key::Char('O'))));
    }

    #[test]
    fn bar_position_cycles() {
        let order = [BarPos::Top, BarPos::Bottom, BarPos::Right, BarPos::Left, BarPos::Top];
        for w in order.windows(2) {
            assert_eq!(w[0].next(), w[1]);
        }
    }
}
