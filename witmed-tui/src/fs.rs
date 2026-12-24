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
        match fs::read(path) {
            Ok(bytes) => String::from_utf8(bytes).map(Some).map_err(|_| "not UTF-8 text".to_string()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write_file(&mut self, path: &str, text: &str) -> Result<(), String> {
        write_atomic(Path::new(path), text).map_err(|e| e.to_string())
    }

    fn exists(&mut self, path: &str) -> bool {
        Path::new(path).exists()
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
}
