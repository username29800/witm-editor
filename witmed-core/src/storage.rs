//! What the editor needs from the outside world. The terminal frontend
//! uses the file system; tests use [`MemoryStorage`].

use std::collections::BTreeMap;

pub type Snippets = BTreeMap<String, String>;

pub trait Storage {
    /// `Ok(None)` when the file does not exist.
    fn read_file(&mut self, path: &str) -> Result<Option<String>, String>;
    fn write_file(&mut self, path: &str, text: &str) -> Result<(), String>;
    fn exists(&mut self, path: &str) -> bool;
    fn load_snippets(&mut self) -> Snippets;
    fn save_snippets(&mut self, snippets: &Snippets) -> Result<(), String>;
    /// Entries of directory `dir`, given as the user typed it ("" is the
    /// current directory). `true` marks a directory. Empty when the
    /// directory cannot be read.
    fn list_dir(&mut self, dir: &str) -> Vec<(String, bool)> {
        let _ = dir;
        Vec::new()
    }
}

#[derive(Clone, Debug, Default)]
pub struct MemoryStorage {
    pub files: BTreeMap<String, String>,
    pub snippets: Snippets,
}

impl Storage for MemoryStorage {
    fn read_file(&mut self, path: &str) -> Result<Option<String>, String> {
        Ok(self.files.get(path).cloned())
    }

    fn write_file(&mut self, path: &str, text: &str) -> Result<(), String> {
        self.files.insert(path.to_string(), text.to_string());
        Ok(())
    }

    fn exists(&mut self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    fn load_snippets(&mut self) -> Snippets {
        self.snippets.clone()
    }

    fn save_snippets(&mut self, snippets: &Snippets) -> Result<(), String> {
        self.snippets = snippets.clone();
        Ok(())
    }

    /// Directories are implied by the `/`-separated file keys.
    fn list_dir(&mut self, dir: &str) -> Vec<(String, bool)> {
        let mut out: BTreeMap<String, bool> = BTreeMap::new();
        for key in self.files.keys() {
            let Some(rest) = key.strip_prefix(dir) else { continue };
            match rest.split_once('/') {
                Some((d, _)) => {
                    out.insert(d.to_string(), true);
                }
                None => {
                    out.entry(rest.to_string()).or_insert(false);
                }
            }
        }
        out.into_iter().filter(|(n, _)| !n.is_empty()).collect()
    }
}
