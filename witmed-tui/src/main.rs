//! witmed terminal frontend.
//!
//! Usage: `witmed [FILE]`

mod app;
mod render;

use std::collections::BTreeMap;
use std::io::{self, stdout};
use std::path::{Path, PathBuf};

use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyboardEnhancementFlags, MouseButton,
    MouseEventKind, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement, EnterAlternateScreen,
    LeaveAlternateScreen,
};
use ratatui::Terminal;
use witmed_core::{Document, Editor, Storage};

use app::{map_key, App};

/// File-system storage: atomic file writes and a JSON snippet store in the
/// platform data directory.
struct FsStorage {
    snippets_path: Option<PathBuf>,
}

impl FsStorage {
    fn new() -> Self {
        let snippets_path = directories::ProjectDirs::from("", "", "witmed")
            .map(|d| d.data_dir().join("snippets.json"));
        FsStorage { snippets_path }
    }
}

impl Storage for FsStorage {
    fn read_file(&mut self, path: &str) -> Result<String, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|_| "UTF-8 텍스트 파일이 아닙니다".into())
    }

    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        let target = Path::new(path);
        let mut tmp = target.as_os_str().to_owned();
        tmp.push(".witmed-tmp");
        std::fs::write(&tmp, contents).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, target).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }

    fn load_snippets(&mut self) -> BTreeMap<String, String> {
        self.snippets_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_snippets(&mut self, snippets: &BTreeMap<String, String>) -> Result<(), String> {
        let path = self.snippets_path.as_ref().ok_or("데이터 디렉터리를 찾을 수 없습니다")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(snippets).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}

fn load(path: Option<String>) -> Result<Editor, String> {
    let storage = Box::new(FsStorage::new());
    let Some(p) = path else {
        return Ok(Editor::new(Document::default(), None, storage));
    };
    match std::fs::read(&p) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes).map_err(|_| format!("{p}: UTF-8 텍스트 파일이 아닙니다"))?;
            Ok(Editor::new(Document::parse(&text), Some(p), storage))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut ed = Editor::new(Document::default(), Some(p), storage);
            ed.message = Some("새 파일".into());
            Ok(ed)
        }
        Err(e) => Err(format!("{p}: {e}")),
    }
}

fn restore_terminal(enhanced: bool) {
    let mut out = stdout();
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen);
    let _ = disable_raw_mode();
}

fn main() {
    let path = std::env::args().nth(1);
    if path.as_deref().is_some_and(|a| a == "-h" || a == "--help") {
        println!("사용법: witmed [파일]");
        return;
    }
    let ed = match load(path) {
        Ok(ed) => ed,
        Err(e) => {
            eprintln!("witmed: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = run(App::new(ed)) {
        eprintln!("witmed: {e}");
        std::process::exit(1);
    }
}

fn run(mut app: App) -> io::Result<()> {
    enable_raw_mode()?;
    let mut out = stdout();
    execute!(out, EnterAlternateScreen, EnableMouseCapture)?;
    // Kitty keyboard protocol lets Shift/Ctrl+Enter reach us where supported.
    let enhanced = supports_keyboard_enhancement().unwrap_or(false)
        && execute!(out, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)).is_ok();

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal(enhanced);
        default_hook(info);
    }));

    let result = (|| -> io::Result<()> {
        let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
        terminal.clear()?;
        loop {
            terminal.draw(|f| render::draw(f, &mut app))?;
            if app.ed.quit {
                return Ok(());
            }
            match event::read()? {
                Event::Key(k) => {
                    if let Some(key) = map_key(k) {
                        app.key(key);
                    }
                }
                Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => app.click(m.column, m.row),
                Event::Paste(text) => {
                    for c in text.chars() {
                        app.key(if c == '\n' { witmed_core::Key::ForceNewline } else { witmed_core::Key::Char(c) });
                    }
                }
                _ => {}
            }
        }
    })();

    restore_terminal(enhanced);
    result
}
