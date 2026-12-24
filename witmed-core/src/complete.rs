//! Keyword-history completion: words typed in this session plus the words
//! within 1 kB before and after the cursor.

use crate::doc::{Document, Pos};
use crate::text::{gbyte, words, words_with_offsets};

/// How far around the cursor the document is scanned, in bytes.
pub const NEARBY_BYTES: usize = 1024;
const HISTORY_CAP: usize = 4096;
const MAX_CANDIDATES: usize = 50;

#[derive(Clone, Debug, Default)]
pub struct Completer {
    /// Oldest first, no duplicates.
    history: Vec<String>,
}

impl Completer {
    /// Remembers the words of text typed in a window.
    pub fn learn(&mut self, text: &str) {
        for w in words(text) {
            if w.chars().count() < 2 {
                continue;
            }
            self.history.retain(|h| h != w);
            self.history.push(w.to_string());
        }
        if self.history.len() > HISTORY_CAP {
            let extra = self.history.len() - HISTORY_CAP;
            self.history.drain(..extra);
        }
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Words starting with `prefix` (and longer than it): the session's
    /// words, most recent first, then nearby document words, nearest first.
    pub fn candidates(&self, prefix: &str, doc: &Document, cursor: Pos) -> Vec<String> {
        if prefix.is_empty() {
            return Vec::new();
        }
        let ok = |w: &str| w.len() > prefix.len() && w.starts_with(prefix);
        let mut out: Vec<String> = Vec::new();
        for w in self.history.iter().rev() {
            if ok(w) && !out.contains(w) {
                out.push(w.clone());
            }
        }
        let mut near: Vec<(usize, &str)> = Vec::new();
        let (region, off) = nearby_region(doc, cursor);
        for (at, w) in words_with_offsets(&region) {
            if ok(w) {
                near.push((at.abs_diff(off), w));
            }
        }
        near.sort_by_key(|(d, _)| *d);
        for (_, w) in near {
            if !out.iter().any(|o| o == w) {
                out.push(w.to_string());
            }
        }
        out.truncate(MAX_CANDIDATES);
        out
    }
}

/// The document text within [`NEARBY_BYTES`] of the cursor, and the cursor's
/// byte offset inside it.
fn nearby_region(doc: &Document, cursor: Pos) -> (String, usize) {
    let lines = doc.lines();
    let cl = cursor.line.min(lines.len() - 1);
    let cb = gbyte(&lines[cl], cursor.col);
    let mut first = cl;
    let mut before = cb;
    while first > 0 && before < NEARBY_BYTES {
        first -= 1;
        before += lines[first].len() + 1;
    }
    let mut last = cl;
    let mut after = lines[cl].len() - cb;
    while last + 1 < lines.len() && after < NEARBY_BYTES {
        last += 1;
        after += lines[last].len() + 1;
    }
    let joined = lines[first..=last].join("\n");
    let off = before;
    let mut start = off.saturating_sub(NEARBY_BYTES);
    while !joined.is_char_boundary(start) {
        start += 1;
    }
    let mut end = (off + NEARBY_BYTES).min(joined.len());
    while !joined.is_char_boundary(end) {
        end -= 1;
    }
    (joined[start..end].to_string(), off - start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_first_then_nearby() {
        let doc = Document::from_text("alpha alphabet\nbeta alps\n");
        let mut c = Completer::default();
        c.learn("alpine al");
        let got = c.candidates("al", &doc, Pos::new(1, 5));
        assert_eq!(got, vec!["alpine", "alps", "alphabet", "alpha"]);
        assert!(c.candidates("", &doc, Pos::new(0, 0)).is_empty());
    }
}
