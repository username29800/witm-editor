//! File-system storage for the terminal frontend.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use witmed_core::{Snippets, Storage};

pub struct FsStorage {
    snippet_file: Option<PathBuf>,
}

impl FsStorage {
    pub fn new() -> Self {
        let snippet_file = directories::ProjectDirs::from("", "", "witmed").map(|d| d.data_dir().join("snippets.json"));
        FsStorage { snippet_file }
    }
}

/// Turns a Unix-style path into one the platform accepts: `~` and `~/…`
/// start at the home directory, and on Windows `/c/…` (as in MSYS and Git
/// Bash) means drive `C:`. `/` works as a separator everywhere; `.` and `..`
/// keep their usual meaning. An empty path is the current directory.
pub fn resolve(path: &str) -> PathBuf {
    if path.is_empty() {
        return PathBuf::from(".");
    }
    if path == "~" || path.starts_with("~/") {
        if let Some(home) = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()) {
            let rest = path[1..].trim_start_matches('/');
            return if rest.is_empty() { home } else { home.join(rest) };
        }
    }
    if cfg!(windows) {
        let b = path.as_bytes();
        if b.len() >= 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && (b.len() == 2 || b[2] == b'/') {
            let drive = (b[1] as char).to_ascii_uppercase();
            return PathBuf::from(format!("{drive}:/{}", path.get(3..).unwrap_or("")));
        }
    }
    PathBuf::from(path)
}

/// Writes through a temporary file and a rename, so a failed write never
/// leaves a half-written file behind.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".witmed-tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

impl Storage for FsStorage {
    fn read_file(&mut self, path: &str) -> Result<Option<String>, String> {
        match fs::read(resolve(path)) {
            Ok(bytes) => String::from_utf8(bytes).map(Some).map_err(|_| "not UTF-8 text".to_string()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write_file(&mut self, path: &str, text: &str) -> Result<(), String> {
        write_atomic(&resolve(path), text).map_err(|e| e.to_string())
    }

    fn exists(&mut self, path: &str) -> bool {
        resolve(path).exists()
    }

    fn load_snippets(&mut self) -> Snippets {
        self.snippet_file
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_snippets(&mut self, snippets: &Snippets) -> Result<(), String> {
        let Some(p) = &self.snippet_file else {
            return Err("no data directory for snippets".into());
        };
        let json = serde_json::to_string_pretty(snippets).map_err(|e| e.to_string())?;
        write_atomic(p, &json).map_err(|e| e.to_string())
    }

    fn list_dir(&mut self, dir: &str) -> Vec<(String, bool)> {
        let Ok(rd) = fs::read_dir(resolve(dir)) else { return Vec::new() };
        rd.flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                // Follows symlinks, so a link to a directory completes as one.
                let is_dir = fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false);
                Some((name, is_dir))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_paths_resolve() {
        assert_eq!(resolve(""), PathBuf::from("."));
        assert_eq!(resolve("./a/b.txt"), PathBuf::from("./a/b.txt"));
        let home = directories::BaseDirs::new().unwrap().home_dir().to_path_buf();
        assert_eq!(resolve("~"), home);
        assert_eq!(resolve("~/x/y"), home.join("x/y"));
        assert_eq!(resolve("~user"), PathBuf::from("~user"));
        if cfg!(windows) {
            assert_eq!(resolve("/c/Users"), PathBuf::from("C:/Users"));
            assert_eq!(resolve("/d"), PathBuf::from("D:/"));
            assert_eq!(resolve("/cd/x"), PathBuf::from("/cd/x"));
        } else {
            assert_eq!(resolve("/c/Users"), PathBuf::from("/c/Users"));
        }
    }

    #[test]
    fn lists_directories_and_files() {
        let dir = std::env::temp_dir().join(format!("witmed-ls-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("f.txt"), "x").unwrap();
        let mut st = FsStorage::new();
        let mut got = st.list_dir(&format!("{}/", dir.to_string_lossy().replace('\\', "/")));
        got.sort();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, [("f.txt".to_string(), false), ("sub".to_string(), true)]);
    }
}
