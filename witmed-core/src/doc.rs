//! The document, reversible edits and the branchless undo stack.

use crate::text::{gbyte, glen, gslice};

/// A position in the document: line index and grapheme column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub const fn new(line: usize, col: usize) -> Self {
        Pos { line, col }
    }
}

/// Where `at` ends up after walking over `text` (lines separated by `\n`).
pub fn advance(at: Pos, text: &str) -> Pos {
    let mut parts = text.split('\n');
    let first = parts.next().unwrap_or("");
    let mut end = Pos::new(at.line, at.col + glen(first));
    for p in parts {
        end = Pos::new(end.line + 1, glen(p));
    }
    end
}

/// One diff: at `at`, the text `removed` was replaced with `inserted`.
/// Swapping the two gives the inverse, which is what undo applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub at: Pos,
    pub removed: String,
    pub inserted: String,
}

impl Edit {
    pub fn insert(at: Pos, text: impl Into<String>) -> Self {
        Edit { at, removed: String::new(), inserted: text.into() }
    }

    pub fn delete(at: Pos, text: impl Into<String>) -> Self {
        Edit { at, removed: text.into(), inserted: String::new() }
    }

    pub fn inverse(&self) -> Edit {
        Edit { at: self.at, removed: self.inserted.clone(), inserted: self.removed.clone() }
    }

    /// Moves a position the way this edit moves the text under it.
    /// A position exactly at the edit stays put (it sticks to the left of
    /// inserted text); positions inside removed text collapse to `at`.
    pub fn adjust(&self, p: Pos) -> Pos {
        if p <= self.at {
            return p;
        }
        let rem_end = advance(self.at, &self.removed);
        if p < rem_end {
            return self.at;
        }
        let ins_end = advance(self.at, &self.inserted);
        if p.line == rem_end.line {
            Pos::new(ins_end.line, ins_end.col + (p.col - rem_end.col))
        } else {
            Pos::new(p.line + ins_end.line - rem_end.line, p.col)
        }
    }
}

/// Text as a list of lines without their line endings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    lines: Vec<String>,
    /// The file used `\r\n`; saving writes it back the same way.
    pub crlf: bool,
    /// The file ended with a line ending.
    pub final_newline: bool,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Document { lines: vec![String::new()], crlf: false, final_newline: true }
    }

    pub fn from_text(text: &str) -> Self {
        let crlf = text.find('\n').is_some_and(|i| i > 0 && text.as_bytes()[i - 1] == b'\r');
        let final_newline = text.is_empty() || text.ends_with('\n');
        let mut lines: Vec<String> =
            text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
        if final_newline && lines.len() > 1 {
            lines.pop();
        }
        Document { lines, crlf, final_newline }
    }

    pub fn to_text(&self) -> String {
        let eol = if self.crlf { "\r\n" } else { "\n" };
        let mut s = self.lines.join(eol);
        if self.final_newline {
            s.push_str(eol);
        }
        s
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn line(&self, i: usize) -> &str {
        self.lines.get(i).map(String::as_str).unwrap_or("")
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn line_len(&self, i: usize) -> usize {
        glen(self.line(i))
    }

    pub fn end(&self) -> Pos {
        let l = self.lines.len() - 1;
        Pos::new(l, self.line_len(l))
    }

    /// Text from `a` to `b` (end exclusive), lines joined with `\n`.
    pub fn text_between(&self, a: Pos, b: Pos) -> String {
        if a.line == b.line {
            return gslice(self.line(a.line), a.col, b.col).to_string();
        }
        let mut s = gslice(self.line(a.line), a.col, usize::MAX).to_string();
        for l in a.line + 1..b.line {
            s.push('\n');
            s.push_str(self.line(l));
        }
        s.push('\n');
        s.push_str(gslice(self.line(b.line), 0, b.col));
        s
    }

    /// Applies an edit. Returns false (and changes nothing) when the text
    /// at `at` is not what the edit says it removes.
    pub fn apply(&mut self, e: &Edit) -> bool {
        let end = advance(e.at, &e.removed);
        if end.line >= self.lines.len() || self.text_between(e.at, end) != e.removed {
            return false;
        }
        let first = self.line(e.at.line);
        let head = first[..gbyte(first, e.at.col)].to_string();
        let last = self.line(end.line);
        let tail = last[gbyte(last, end.col)..].to_string();
        let mut new: Vec<String> = e.inserted.split('\n').map(str::to_string).collect();
        new[0].insert_str(0, &head);
        new.last_mut().expect("split yields one part").push_str(&tail);
        self.lines.splice(e.at.line..=end.line, new);
        true
    }

    /// The edit that removes line `l` completely (or empties it when it is
    /// the only line).
    pub fn delete_line_edit(&self, l: usize) -> Edit {
        let text = self.line(l).to_string();
        if self.lines.len() == 1 {
            Edit::delete(Pos::new(0, 0), text)
        } else if l + 1 < self.lines.len() {
            Edit::delete(Pos::new(l, 0), text + "\n")
        } else {
            Edit::delete(Pos::new(l - 1, self.line_len(l - 1)), format!("\n{text}"))
        }
    }
}

/// One undo step: the edits in the order they were applied, and the cursor
/// before and after.
#[derive(Clone, Debug, Default)]
pub struct Step {
    pub edits: Vec<Edit>,
    pub before: Pos,
    pub after: Pos,
}

/// Branchless undo stack of diffs: recording a new step drops the redo list.
#[derive(Clone, Debug, Default)]
pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl History {
    pub fn record(&mut self, step: Step) {
        if !step.edits.is_empty() {
            self.undo.push(step);
            self.redo.clear();
        }
    }

    pub fn take_undo(&mut self) -> Option<Step> {
        self.undo.pop()
    }

    pub fn take_redo(&mut self) -> Option<Step> {
        self.redo.pop()
    }

    pub fn push_redo(&mut self, s: Step) {
        self.redo.push(s);
    }

    pub fn push_undo(&mut self, s: Step) {
        self.undo.push(s);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_text() {
        for t in ["", "a", "a\n", "a\nb", "a\r\nb\r\n", "\n\n"] {
            assert_eq!(Document::from_text(t).to_text(), if t.is_empty() { "\n" } else { t });
        }
    }

    #[test]
    fn apply_and_inverse() {
        let mut d = Document::from_text("hello\nworld\n");
        let e = Edit { at: Pos::new(0, 2), removed: "llo\nwo".into(), inserted: "y\n\nx".into() };
        assert!(d.apply(&e));
        assert_eq!(d.lines(), ["hey", "", "xrld"]);
        assert!(d.apply(&e.inverse()));
        assert_eq!(d.lines(), ["hello", "world"]);
    }

    #[test]
    fn adjust_positions() {
        let e = Edit::delete(Pos::new(1, 0), "abc\n");
        assert_eq!(e.adjust(Pos::new(2, 3)), Pos::new(1, 3));
        assert_eq!(e.adjust(Pos::new(1, 2)), Pos::new(1, 0));
        let i = Edit::insert(Pos::new(0, 1), "x\ny");
        assert_eq!(i.adjust(Pos::new(0, 1)), Pos::new(0, 1));
        assert_eq!(i.adjust(Pos::new(0, 3)), Pos::new(1, 3));
    }

    #[test]
    fn delete_lines() {
        let mut d = Document::from_text("a\nb\nc");
        assert!(d.apply(&d.delete_line_edit(2)));
        assert!(d.apply(&d.delete_line_edit(0)));
        assert_eq!(d.lines(), ["b"]);
        assert!(d.apply(&d.delete_line_edit(0)));
        assert_eq!(d.lines(), [""]);
    }
}
