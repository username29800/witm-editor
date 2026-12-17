//! Line buffer, reversible edits and the branchless undo/redo diff stack.

use crate::text::{gbyte, glen};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Pos {
    pub line: usize,
    /// Grapheme index within the line.
    pub col: usize,
}

impl Pos {
    pub const fn new(line: usize, col: usize) -> Self {
        Pos { line, col }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    Lf,
    CrLf,
}

/// Text held as lines without terminators. Always has at least one line.
/// Line endings are normalised to `\n` internally and restored on save.
#[derive(Clone, Debug)]
pub struct Document {
    lines: Vec<String>,
    pub eol: Eol,
    pub trailing_newline: bool,
}

impl Default for Document {
    fn default() -> Self {
        Document {
            lines: vec![String::new()],
            eol: if cfg!(windows) { Eol::CrLf } else { Eol::Lf },
            trailing_newline: true,
        }
    }
}

impl Document {
    pub fn parse(s: &str) -> Self {
        let eol = if s.contains("\r\n") { Eol::CrLf } else { Eol::Lf };
        let norm = s.replace("\r\n", "\n");
        let trailing_newline = norm.ends_with('\n');
        let body = norm.strip_suffix('\n').unwrap_or(&norm);
        let lines = body.split('\n').map(str::to_owned).collect();
        Document {
            lines,
            eol,
            trailing_newline,
        }
    }

    pub fn serialize(&self) -> String {
        let sep = match self.eol {
            Eol::Lf => "\n",
            Eol::CrLf => "\r\n",
        };
        let mut out = self.lines.join(sep);
        if self.trailing_newline {
            out.push_str(sep);
        }
        out
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn line(&self, i: usize) -> &str {
        &self.lines[i]
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn line_len(&self, i: usize) -> usize {
        glen(&self.lines[i])
    }

    pub fn end_of(&self, line: usize) -> Pos {
        Pos::new(line, self.line_len(line))
    }

    /// Position reached after walking over `text` from `p`.
    pub fn advance(p: Pos, text: &str) -> Pos {
        let mut parts = text.split('\n');
        let first = parts.next().unwrap_or("");
        let mut end = Pos::new(p.line, p.col + glen(first));
        for part in parts {
            end = Pos::new(end.line + 1, glen(part));
        }
        end
    }

    /// Insert raw text (may contain `\n`) and return the end position.
    fn insert(&mut self, p: Pos, text: &str) -> Pos {
        let line = &self.lines[p.line];
        let b = gbyte(line, p.col);
        let head = line[..b].to_owned();
        let tail = line[b..].to_owned();
        let parts: Vec<&str> = text.split('\n').collect();
        if parts.len() == 1 {
            self.lines[p.line] = format!("{head}{text}{tail}");
        } else {
            let mut new_lines = Vec::with_capacity(parts.len());
            new_lines.push(format!("{head}{}", parts[0]));
            for mid in &parts[1..parts.len() - 1] {
                new_lines.push((*mid).to_owned());
            }
            new_lines.push(format!("{}{tail}", parts[parts.len() - 1]));
            self.lines.splice(p.line..=p.line, new_lines);
        }
        Document::advance(p, text)
    }

    pub fn text_range(&self, a: Pos, b: Pos) -> String {
        if a.line == b.line {
            let l = &self.lines[a.line];
            return l[gbyte(l, a.col)..gbyte(l, b.col)].to_owned();
        }
        let first = &self.lines[a.line];
        let mut out = first[gbyte(first, a.col)..].to_owned();
        for l in &self.lines[a.line + 1..b.line] {
            out.push('\n');
            out.push_str(l);
        }
        let last = &self.lines[b.line];
        out.push('\n');
        out.push_str(&last[..gbyte(last, b.col)]);
        out
    }

    fn delete(&mut self, a: Pos, b: Pos) {
        let first = &self.lines[a.line];
        let head = first[..gbyte(first, a.col)].to_owned();
        let last = &self.lines[b.line];
        let tail = last[gbyte(last, b.col)..].to_owned();
        self.lines
            .splice(a.line..=b.line, std::iter::once(format!("{head}{tail}")));
    }
}

/// One reversible change. `Delete::text` is the exact removed text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Insert { at: Pos, text: String },
    Delete { at: Pos, text: String },
}

impl Edit {
    pub fn apply(&self, doc: &mut Document) {
        match self {
            Edit::Insert { at, text } => {
                doc.insert(*at, text);
            }
            Edit::Delete { at, text } => {
                let end = Document::advance(*at, text);
                doc.delete(*at, end);
            }
        }
    }

    pub fn inverse(&self) -> Edit {
        match self.clone() {
            Edit::Insert { at, text } => Edit::Delete { at, text },
            Edit::Delete { at, text } => Edit::Insert { at, text },
        }
    }

    /// Move an anchor so it keeps pointing at the same text after this edit.
    /// Anchors stick to the left of inserted text (range markers must stay at
    /// line start).
    pub fn adjust(&self, m: Pos) -> Pos {
        match self {
            Edit::Insert { at, text } => {
                if m <= *at {
                    return m;
                }
                let end = Document::advance(*at, text);
                if m.line == at.line {
                    Pos::new(end.line, end.col + (m.col - at.col))
                } else {
                    Pos::new(m.line + (end.line - at.line), m.col)
                }
            }
            Edit::Delete { at, text } => {
                let end = Document::advance(*at, text);
                if m <= *at {
                    m
                } else if m < end {
                    *at
                } else if m.line == end.line {
                    Pos::new(at.line, at.col + (m.col - end.col))
                } else {
                    Pos::new(m.line - (end.line - at.line), m.col)
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Transaction {
    pub edits: Vec<Edit>,
    pub cursor_before: Pos,
    pub cursor_after: Pos,
}

/// Branchless diff stack: a new transaction discards the redo stack.
#[derive(Default, Debug)]
pub struct History {
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
}

impl History {
    pub fn push(&mut self, tx: Transaction) {
        if tx.edits.is_empty() {
            return;
        }
        self.undo.push(tx);
        self.redo.clear();
    }

    pub fn undo(&mut self, doc: &mut Document) -> Option<Pos> {
        let tx = self.undo.pop()?;
        for e in tx.edits.iter().rev() {
            e.inverse().apply(doc);
        }
        let p = tx.cursor_before;
        self.redo.push(tx);
        Some(p)
    }

    pub fn redo(&mut self, doc: &mut Document) -> Option<Pos> {
        let tx = self.redo.pop()?;
        for e in &tx.edits {
            e.apply(doc);
        }
        let p = tx.cursor_after;
        self.undo.push(tx);
        Some(p)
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
    fn roundtrip_crlf() {
        let d = Document::parse("a\r\nb\r\n");
        assert_eq!(d.lines(), ["a", "b"]);
        assert_eq!(d.serialize(), "a\r\nb\r\n");
        let d = Document::parse("x\ny");
        assert_eq!(d.serialize(), "x\ny");
    }

    #[test]
    fn insert_delete_inverse() {
        let mut d = Document::parse("hello\nworld\n");
        let e = Edit::Insert { at: Pos::new(0, 2), text: "XX\nYY".into() };
        e.apply(&mut d);
        assert_eq!(d.lines(), ["heXX", "YYllo", "world"]);
        e.inverse().apply(&mut d);
        assert_eq!(d.lines(), ["hello", "world"]);
    }

    #[test]
    fn anchors() {
        let ins = Edit::Insert { at: Pos::new(1, 0), text: "ab\n".into() };
        assert_eq!(ins.adjust(Pos::new(1, 0)), Pos::new(1, 0));
        assert_eq!(ins.adjust(Pos::new(1, 3)), Pos::new(2, 3));
        assert_eq!(ins.adjust(Pos::new(4, 0)), Pos::new(5, 0));
        let del = Edit::Delete { at: Pos::new(1, 0), text: "xyz\n".into() };
        assert_eq!(del.adjust(Pos::new(3, 2)), Pos::new(2, 2));
        assert_eq!(del.adjust(Pos::new(1, 2)), Pos::new(1, 0));
    }
}
