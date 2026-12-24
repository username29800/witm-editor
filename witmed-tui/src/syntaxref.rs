//! Registration of extra syntax files through `wmed_syntaxref.xml` in the
//! current directory.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use witmed_core::syntax::{parse_references, write_references, Syntax, SyntaxSet};
use witmed_core::Lang;

use crate::fs::write_atomic;

pub const REF_FILE: &str = "wmed_syntaxref.xml";

/// Registered paths; a missing reference file means none.
pub fn read_refs() -> Result<Vec<String>, String> {
    match fs::read_to_string(REF_FILE) {
        Ok(s) => parse_references(&s).map_err(|e| format!("{REF_FILE}: {e}")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{REF_FILE}: {e}")),
    }
}

fn load(path: &str) -> Result<Syntax, String> {
    let xml = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Syntax::from_xml(&xml).map_err(|e| format!("{path}: {e}"))
}

fn same(a: &str, b: &str) -> bool {
    a == b
        || matches!((Path::new(a).canonicalize(), Path::new(b).canonicalize()), (Ok(x), Ok(y)) if x == y)
}

pub fn register(path: &str, lang: Lang) -> Result<String, String> {
    let syn = load(path)?;
    let mut refs = read_refs()?;
    if refs.iter().any(|r| same(r, path)) {
        return Err(match lang {
            Lang::En => format!("{path} is already registered"),
            Lang::Ko => format!("{path}는 이미 등록되어 있습니다"),
        });
    }
    refs.push(path.to_string());
    write_atomic(Path::new(REF_FILE), &write_references(&refs)).map_err(|e| format!("{REF_FILE}: {e}"))?;
    Ok(match lang {
        Lang::En => format!("Registered {} ({path}) in {REF_FILE}", syn.name),
        Lang::Ko => format!("{} ({path})를 {REF_FILE}에 등록했습니다", syn.name),
    })
}

pub fn unregister(path: &str, lang: Lang) -> Result<String, String> {
    let mut refs = read_refs()?;
    let before = refs.len();
    refs.retain(|r| !same(r, path));
    if refs.len() == before {
        return Err(match lang {
            Lang::En => format!("{path} is not registered in {REF_FILE}"),
            Lang::Ko => format!("{path}는 {REF_FILE}에 등록되어 있지 않습니다"),
        });
    }
    write_atomic(Path::new(REF_FILE), &write_references(&refs)).map_err(|e| format!("{REF_FILE}: {e}"))?;
    Ok(match lang {
        Lang::En => format!("Unregistered {path}"),
        Lang::Ko => format!("{path} 등록을 해제했습니다"),
    })
}

/// Text for `--list-syntax`.
pub fn list(lang: Lang) -> String {
    let mut out = String::from(lang.pick("Built-in:\n", "기본 제공:\n"));
    for s in SyntaxSet::builtin().iter() {
        out.push_str(&format!("  {:<12} {}\n", s.name, s.extensions.join(" ")));
    }
    out.push_str(&format!("{} ({REF_FILE}):\n", lang.pick("Registered", "등록됨")));
    match read_refs() {
        Ok(refs) if refs.is_empty() => out.push_str(lang.pick("  (none)\n", "  (없음)\n")),
        Ok(refs) => {
            for r in refs {
                match load(&r) {
                    Ok(s) => out.push_str(&format!("  {:<12} {} [{r}]\n", s.name, s.extensions.join(" "))),
                    Err(e) => out.push_str(&format!("  {} {e}\n", lang.pick("ERROR", "오류"))),
                }
            }
        }
        Err(e) => out.push_str(&format!("  {} {e}\n", lang.pick("ERROR", "오류"))),
    }
    out
}

/// Built-in syntaxes plus every registered one that loads; the problems
/// found on the way are returned for the status line.
pub fn load_all() -> (SyntaxSet, Vec<String>) {
    let mut set = SyntaxSet::builtin();
    let mut problems = Vec::new();
    match read_refs() {
        Ok(refs) => {
            for r in refs {
                match load(&r) {
                    Ok(s) => set.add(s),
                    Err(e) => problems.push(e),
                }
            }
        }
        Err(e) => problems.push(e),
    }
    (set, problems)
}
