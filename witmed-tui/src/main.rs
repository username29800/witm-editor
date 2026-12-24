//! witmed — windowed-input text mode editor (terminal frontend).

mod app;
mod fs;
mod render;
mod syntaxref;

use std::io::{self, Write};
use std::process::ExitCode;

use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::supports_keyboard_enhancement;
use witmed_core::{Editor, Lang};

enum Cmd {
    Edit(Option<String>),
    Register(String),
    Unregister(String),
    List,
    Help,
}

fn usage(lang: Lang) -> &'static str {
    lang.pick(
        "witmed — windowed-input text mode editor

Usage:
  witmed [--lang en|ko] [FILE]
  witmed --register-syntax FILE     add a syntax rule file to wmed_syntaxref.xml
  witmed --unregister-syntax FILE   remove it again
  witmed --list-syntax              list built-in and registered syntaxes
  witmed --help

The language can also be set with WITMED_LANG=en|ko (English is the default).
wmed_syntaxref.xml is read from the current directory.",
        "witmed — 창 입력 텍스트 모드 편집기

사용법:
  witmed [--lang en|ko] [파일]
  witmed --register-syntax 파일     문법 규칙 파일을 wmed_syntaxref.xml에 등록
  witmed --unregister-syntax 파일   등록 해제
  witmed --list-syntax              기본 제공 및 등록된 문법 목록
  witmed --help

언어는 WITMED_LANG=en|ko 로도 정할 수 있습니다 (기본값: 영어).
wmed_syntaxref.xml은 현재 디렉터리에서 읽습니다.",
    )
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<(Lang, Cmd), String> {
    let mut lang = std::env::var("WITMED_LANG").ok().and_then(|v| Lang::parse(&v)).unwrap_or_default();
    let mut cmd: Option<Cmd> = None;
    let mut file: Option<String> = None;
    let set = |cmd: &mut Option<Cmd>, c: Cmd| {
        if cmd.is_some() {
            Err("only one of --register-syntax, --unregister-syntax, --list-syntax, --help".to_string())
        } else {
            *cmd = Some(c);
            Ok(())
        }
    };
    while let Some(a) = args.next() {
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let mut value = |what: &str| -> Result<String, String> {
            inline.clone().or_else(|| args.next()).ok_or_else(|| format!("{what} needs a value"))
        };
        match name.as_str() {
            "--lang" => {
                let v = value("--lang")?;
                lang = Lang::parse(&v).ok_or_else(|| format!("unknown language '{v}' (use en or ko)"))?;
            }
            "--register-syntax" => set(&mut cmd, Cmd::Register(value("--register-syntax")?))?,
            "--unregister-syntax" => set(&mut cmd, Cmd::Unregister(value("--unregister-syntax")?))?,
            "--list-syntax" => set(&mut cmd, Cmd::List)?,
            "-h" | "--help" => set(&mut cmd, Cmd::Help)?,
            s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option '{s}'")),
            _ => {
                if file.replace(a).is_some() {
                    return Err("only one file can be opened".into());
                }
            }
        }
    }
    Ok((lang, cmd.unwrap_or(Cmd::Edit(file))))
}

fn main() -> ExitCode {
    let (lang, cmd) = match parse_args(std::env::args().skip(1)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("witmed: {e}\n\n{}", usage(Lang::En));
            return ExitCode::from(2);
        }
    };
    let report = |r: Result<String, String>| match r {
        Ok(m) => {
            println!("{m}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("witmed: {e}");
            ExitCode::FAILURE
        }
    };
    match cmd {
        Cmd::Help => {
            println!("{}", usage(lang));
            ExitCode::SUCCESS
        }
        Cmd::List => {
            print!("{}", syntaxref::list(lang));
            ExitCode::SUCCESS
        }
        Cmd::Register(p) => report(syntaxref::register(&p, lang)),
        Cmd::Unregister(p) => report(syntaxref::unregister(&p, lang)),
        Cmd::Edit(file) => match edit(lang, file) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("witmed: {e}");
                ExitCode::FAILURE
            }
        },
    }
}

fn edit(lang: Lang, file: Option<String>) -> io::Result<()> {
    let mut ed = Editor::new(Box::new(fs::FsStorage::new()), lang);
    if let Some(f) = &file {
        ed.open(f);
    }
    let (syntaxes, problems) = syntaxref::load_all();
    if !problems.is_empty() {
        let head = match lang {
            Lang::En => format!("{} syntax file problem(s): ", problems.len()),
            Lang::Ko => format!("문법 파일 문제 {}건: ", problems.len()),
        };
        ed.message = Some(head + &problems.join("; "));
    }
    let mut app = app::App::new(ed, syntaxes);

    let mut term = ratatui::init();
    let enhanced = matches!(supports_keyboard_enhancement(), Ok(true));
    let mut out = io::stdout();
    execute!(out, EnableMouseCapture, EnableBracketedPaste)?;
    if enhanced {
        execute!(out, PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let mut out = io::stdout();
        if enhanced {
            let _ = execute!(out, PopKeyboardEnhancementFlags);
        }
        let _ = execute!(out, DisableMouseCapture, DisableBracketedPaste);
        prev(info);
    }));
    let result = app.run(&mut term);
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(out, DisableMouseCapture, DisableBracketedPaste);
    let _ = out.flush();
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: &[&str]) -> Result<(Lang, Cmd), String> {
        parse_args(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn args() {
        assert!(matches!(parse(&["--lang", "ko", "a.txt"]), Ok((Lang::Ko, Cmd::Edit(Some(f)))) if f == "a.txt"));
        assert!(matches!(parse(&["--lang=en"]), Ok((Lang::En, Cmd::Edit(None)))));
        assert!(parse(&["--lang"]).is_err());
        assert!(parse(&["--lang=fr"]).is_err());
        assert!(matches!(parse(&["--register-syntax", "x.xml"]), Ok((_, Cmd::Register(p))) if p == "x.xml"));
        assert!(parse(&["--list-syntax", "--help"]).is_err());
        assert!(parse(&["a", "b"]).is_err());
    }
}
