//! Registered syntax definitions. References are kept in `wmed_syntaxref.xml`
//! in the directory witmed is started from; relative paths in it are resolved
//! against that directory.

use std::path::{Path, PathBuf};

use witmed_core::syntax::{parse_references, write_references, Syntax, SyntaxSet};
use witmed_core::Lang;

pub const REF_FILE: &str = "wmed_syntaxref.xml";

/// Paths listed in the reference file; a missing file means none.
pub fn read_refs(dir: &Path) -> Result<Vec<String>, String> {
    match std::fs::read_to_string(dir.join(REF_FILE)) {
        Ok(text) => parse_references(&text).map_err(|e| format!("{REF_FILE}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{REF_FILE}: {e}")),
    }
}

fn write_refs(dir: &Path, refs: &[String]) -> Result<(), String> {
    let target = dir.join(REF_FILE);
    let tmp = dir.join(format!("{REF_FILE}.witmed-tmp"));
    std::fs::write(&tmp, write_references(refs)).map_err(|e| format!("{REF_FILE}: {e}"))?;
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{REF_FILE}: {e}")
    })
}

pub fn resolve(dir: &Path, path: &str) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() { p.to_path_buf() } else { dir.join(p) }
}

pub fn load_file(path: &Path) -> Result<Syntax, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    Syntax::from_xml(&text)
}

/// Whether two references name the same file.
fn same(dir: &Path, a: &str, b: &str) -> bool {
    let (ra, rb) = (resolve(dir, a), resolve(dir, b));
    match (ra.canonicalize(), rb.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => ra == rb,
    }
}

/// Check `file` is a valid definition, then add it to the reference file.
/// Returns the syntax name.
pub fn register(dir: &Path, file: &str, lang: Lang) -> Result<String, String> {
    let syntax = load_file(&resolve(dir, file)).map_err(|e| format!("{file}: {e}"))?;
    let mut refs = read_refs(dir)?;
    if refs.iter().any(|r| same(dir, r, file)) {
        return Err(lang.pick(format!("{file} is already registered"), format!("{file}은(는) 이미 등록되어 있습니다")));
    }
    refs.push(file.to_owned());
    write_refs(dir, &refs)?;
    Ok(syntax.name)
}

pub fn unregister(dir: &Path, file: &str, lang: Lang) -> Result<(), String> {
    let mut refs = read_refs(dir)?;
    let before = refs.len();
    refs.retain(|r| !same(dir, r, file));
    if refs.len() == before {
        return Err(lang.pick(format!("{file} is not registered"), format!("{file}은(는) 등록되어 있지 않습니다")));
    }
    write_refs(dir, &refs)
}

pub struct Entry {
    pub path: String,
    pub result: Result<Syntax, String>,
}

/// Every reference with the result of loading it.
pub fn load_registered(dir: &Path) -> Result<Vec<Entry>, String> {
    Ok(read_refs(dir)?
        .into_iter()
        .map(|path| Entry { result: load_file(&resolve(dir, &path)), path })
        .collect())
}

/// Built-ins plus every registered definition that loads; problems are
/// returned as messages instead of stopping start-up.
pub fn load_all(dir: &Path) -> (SyntaxSet, Vec<String>) {
    let mut set = SyntaxSet::builtin();
    let mut problems = Vec::new();
    match load_registered(dir) {
        Ok(entries) => {
            for e in entries {
                match e.result {
                    Ok(s) => set.add(s),
                    Err(err) => problems.push(format!("{}: {err}", e.path)),
                }
            }
        }
        Err(e) => problems.push(e),
    }
    (set, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("witmed-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const LUA: &str = r#"<syntax name="Lua" extensions="lua"><region class="comment" start="--"/><keywords class="keyword">local function end</keywords></syntax>"#;

    #[test]
    fn register_list_and_unregister() {
        let tmp = TempDir::new("reg");
        let dir = tmp.0.as_path();
        std::fs::create_dir(dir.join("syntax")).unwrap();
        std::fs::write(dir.join("syntax/lua.xml"), LUA).unwrap();
        std::fs::write(dir.join("broken.xml"), "<syntax name=\"x\"><bogus/></syntax>").unwrap();

        assert_eq!(read_refs(dir).unwrap(), Vec::<String>::new());
        assert_eq!(register(dir, "syntax/lua.xml", Lang::En).unwrap(), "Lua");
        assert!(dir.join(REF_FILE).exists());
        assert!(register(dir, "syntax/lua.xml", Lang::En).unwrap_err().contains("already registered"));
        // An invalid definition is refused and not recorded.
        assert!(register(dir, "broken.xml", Lang::En).unwrap_err().contains("unknown element <bogus>"));
        assert!(register(dir, "missing.xml", Lang::En).is_err());
        assert_eq!(read_refs(dir).unwrap(), ["syntax/lua.xml"]);

        let (set, problems) = load_all(dir);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(set.for_path("init.lua").unwrap().name, "Lua");

        // A referenced file that later breaks is reported, not fatal.
        std::fs::write(dir.join("syntax/lua.xml"), "<syntax").unwrap();
        let (set, problems) = load_all(dir);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("syntax/lua.xml: "));
        assert!(set.for_path("a.rs").is_some(), "built-ins still load");

        unregister(dir, "syntax/lua.xml", Lang::En).unwrap();
        assert!(read_refs(dir).unwrap().is_empty());
        assert!(unregister(dir, "syntax/lua.xml", Lang::En).unwrap_err().contains("not registered"));
    }

    #[test]
    fn broken_reference_file_is_reported() {
        let tmp = TempDir::new("badref");
        std::fs::write(tmp.0.join(REF_FILE), "<nope/>").unwrap();
        let (_, problems) = load_all(&tmp.0);
        assert!(problems[0].starts_with(REF_FILE), "{problems:?}");
    }
}
