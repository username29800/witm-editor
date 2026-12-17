//! witmed terminal frontend.
//!
//! Usage: `witmed [--lang en|ko] [FILE]`

mod app;
mod render;
mod syntaxref;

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
use witmed_core::{Document, Editor, Lang, Storage};

use app::{map_key, App};

/// File-system storage: atomic file writes and a JSON snippet store in the
/// platform data directory.
struct FsStorage {
    snippets_path: Option<PathBuf>,
    lang: Lang,
}

impl FsStorage {
    fn new(lang: Lang) -> Self {
        let snippets_path = directories::ProjectDirs::from("", "", "witmed")
            .map(|d| d.data_dir().join("snippets.json"));
        FsStorage { snippets_path, lang }
    }
}

fn not_utf8(lang: Lang) -> String {
    lang.pick("not a UTF-8 text file", "UTF-8 텍스트 파일이 아닙니다").into()
}

impl Storage for FsStorage {
    fn read_file(&mut self, path: &str) -> Result<String, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|_| not_utf8(self.lang))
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
        let path = self
            .snippets_path
            .as_ref()
            .ok_or(self.lang.pick("no data directory found", "데이터 디렉터리를 찾을 수 없습니다"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(snippets).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}

fn load(path: Option<String>, lang: Lang) -> Result<Editor, String> {
    let storage = Box::new(FsStorage::new(lang));
    let mut ed = match path {
        None => Editor::new(Document::default(), None, storage),
        Some(p) => match std::fs::read(&p) {
            Ok(bytes) => {
                let text = String::from_utf8(bytes).map_err(|_| format!("{p}: {}", not_utf8(lang)))?;
                Editor::new(Document::parse(&text), Some(p), storage)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut ed = Editor::new(Document::default(), Some(p), storage);
                ed.message = Some(lang.pick("New file", "새 파일").into());
                ed
            }
            Err(e) => return Err(format!("{p}: {e}")),
        },
    };
    ed.lang = lang;
    Ok(ed)
}

enum Command {
    Edit,
    Help,
    RegisterSyntax(String),
    UnregisterSyntax(String),
    ListSyntax,
}

struct Args {
    path: Option<String>,
    lang: Lang,
    command: Command,
}

/// `witmed [--lang en|ko] [FILE]`; `WITMED_LANG` sets the default language.
fn parse_args() -> Result<Args, String> {
    let mut lang = match std::env::var("WITMED_LANG") {
        Ok(v) if !v.is_empty() => Lang::parse(&v).ok_or(format!("WITMED_LANG: unknown language '{v}' (use en or ko)"))?,
        _ => Lang::default(),
    };
    let (mut path, mut command) = (None, Command::Edit);
    let mut it = std::env::args().skip(1);
    /// `--name value` or `--name=value`.
    fn option_value(arg: &str, name: &str, it: &mut impl Iterator<Item = String>) -> Result<Option<String>, String> {
        if arg == name {
            it.next().map(Some).ok_or(format!("{name} needs a value"))
        } else {
            Ok(arg.strip_prefix(name).and_then(|r| r.strip_prefix('=')).map(str::to_owned))
        }
    }
    while let Some(arg) = it.next() {
        if let Some(v) = option_value(&arg, "--lang", &mut it)? {
            lang = Lang::parse(&v).ok_or(format!("--lang: unknown language '{v}' (use en or ko)"))?;
        } else if let Some(v) = option_value(&arg, "--register-syntax", &mut it)? {
            command = Command::RegisterSyntax(v);
        } else if let Some(v) = option_value(&arg, "--unregister-syntax", &mut it)? {
            command = Command::UnregisterSyntax(v);
        } else if arg == "--list-syntax" {
            command = Command::ListSyntax;
        } else if arg == "-h" || arg == "--help" {
            command = Command::Help;
        } else if arg.starts_with("--") {
            return Err(format!("unknown option '{arg}' (see --help)"));
        } else if path.is_none() {
            path = Some(arg);
        } else {
            return Err(format!("unexpected argument '{arg}'"));
        }
    }
    Ok(Args { path, lang, command })
}

/// Run a syntax-registry command; returns the process exit code.
fn syntax_command(command: &Command, lang: Lang) -> i32 {
    let dir = match std::env::current_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("witmed: {e}");
            return 1;
        }
    };
    let reffile = dir.join(syntaxref::REF_FILE);
    let result = match command {
        Command::RegisterSyntax(file) => syntaxref::register(&dir, file, lang).map(|name| {
            println!(
                "{}",
                lang.pick(
                    format!("Registered {file} ({name}) in {}", reffile.display()),
                    format!("{file} ({name})을(를) {}에 등록했습니다", reffile.display()),
                )
            );
        }),
        Command::UnregisterSyntax(file) => syntaxref::unregister(&dir, file, lang).map(|()| {
            println!(
                "{}",
                lang.pick(
                    format!("Removed {file} from {}", reffile.display()),
                    format!("{}에서 {file}을(를) 제거했습니다", reffile.display()),
                )
            );
        }),
        _ => {
            list_syntax(&dir, &reffile, lang);
            Ok(())
        }
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("witmed: {e}");
            1
        }
    }
}

fn describe(s: &witmed_core::syntax::Syntax) -> String {
    let mut targets: Vec<String> = s.extensions.iter().map(|e| format!(".{e}")).collect();
    targets.extend(s.filenames.iter().cloned());
    format!("{} ({})", s.name, targets.join(" "))
}

fn list_syntax(dir: &Path, reffile: &Path, lang: Lang) {
    println!("{}", lang.pick("Built-in syntaxes:", "기본 문법:"));
    for s in witmed_core::syntax::SyntaxSet::builtin().iter() {
        println!("  {}", describe(s));
    }
    println!();
    println!("{}", lang.pick(format!("Registered in {}:", reffile.display()), format!("{}에 등록된 문법:", reffile.display())));
    match syntaxref::load_registered(dir) {
        Err(e) => println!("  {} {e}", lang.pick("ERROR", "오류")),
        Ok(entries) if entries.is_empty() => println!("  {}", lang.pick("(none)", "(없음)")),
        Ok(entries) => {
            for e in entries {
                match e.result {
                    Ok(s) => println!("  {}  OK  {}", e.path, describe(&s)),
                    Err(err) => println!("  {}  {}  {err}", e.path, lang.pick("ERROR", "오류")),
                }
            }
        }
    }
}

fn print_help(lang: Lang) {
    println!(
        "{}",
        lang.pick(
            "Usage: witmed [--lang en|ko] [FILE]\n\
             \x20      witmed --register-syntax FILE.xml | --unregister-syntax FILE.xml | --list-syntax\n\n\
             --lang en|ko               UI language (default: en; also set by WITMED_LANG)\n\
             --register-syntax FILE     check a syntax definition and record it in\n\
             \x20                          ./wmed_syntaxref.xml (current directory)\n\
             --unregister-syntax FILE   remove a definition from ./wmed_syntaxref.xml\n\
             --list-syntax              show built-in and registered syntaxes\n\n\
             Quit with Q (shift-q) or Ctrl-Q.",
            "사용법: witmed [--lang en|ko] [파일]\n\
             \x20      witmed --register-syntax 파일.xml | --unregister-syntax 파일.xml | --list-syntax\n\n\
             --lang en|ko               화면 언어 (기본값: en, WITMED_LANG 환경 변수로도 설정)\n\
             --register-syntax 파일     문법 정의를 검사한 뒤 현재 디렉터리의\n\
             \x20                          ./wmed_syntaxref.xml에 기록\n\
             --unregister-syntax 파일   ./wmed_syntaxref.xml에서 정의를 제거\n\
             --list-syntax              기본 문법과 등록된 문법 목록\n\n\
             종료는 Q (shift-q) 또는 Ctrl-Q.",
        )
    );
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
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("witmed: {e}");
            std::process::exit(2);
        }
    };
    match args.command {
        Command::Edit => {}
        Command::Help => return print_help(args.lang),
        ref other => std::process::exit(syntax_command(other, args.lang)),
    }
    let lang = args.lang;
    let mut ed = match load(args.path, lang) {
        Ok(ed) => ed,
        Err(e) => {
            eprintln!("witmed: {e}");
            std::process::exit(1);
        }
    };
    // Registered syntaxes come from ./wmed_syntaxref.xml in the start directory.
    let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let (syntaxes, problems) = syntaxref::load_all(&dir);
    if let Some(first) = problems.first() {
        let more = problems.len() - 1;
        let extra = if more > 0 { lang.pick(format!(" (+{more} more)"), format!(" (외 {more}건)")) } else { String::new() };
        ed.message = Some(lang.pick(
            format!("Syntax file problem: {first}{extra}; see --list-syntax"),
            format!("문법 파일 문제: {first}{extra} (--list-syntax로 확인)"),
        ));
    }
    if let Err(e) = run(App::with_syntaxes(ed, syntaxes)) {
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
