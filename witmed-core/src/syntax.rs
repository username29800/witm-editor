//! Syntax highlighting driven by XML rule files.
//!
//! ```xml
//! <syntax name="Lua" extensions="lua" filenames="" shebang="lua">
//!   <style class="keyword" color="magenta" bold="true"/>
//!   <region class="comment" start="--[[" end="]]" multiline="true"/>
//!   <region class="comment" start="--" end="$"/>
//!   <region class="string" start="&quot;" end="&quot;" escape="\"/>
//!   <keywords class="keyword">and break do else end for function if</keywords>
//!   <pattern class="number" regex="\b[0-9]+(\.[0-9]+)?\b"/>
//! </syntax>
//! ```
//!
//! At each position the rules are tried in file order and the first one
//! that matches wins. A `multiline` region that is still open at the end of
//! a line carries over to the next line.

use std::collections::HashSet;

use regex::Regex;

use crate::text::is_word_char;

/// Colour names accepted in `<style color="...">` (besides `#rrggbb`).
pub const COLOR_NAMES: &[&str] = &[
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "gray", "darkgray", "lightred",
    "lightgreen", "lightyellow", "lightblue", "lightmagenta", "lightcyan", "white",
];

pub fn is_valid_color(c: &str) -> bool {
    let c = c.to_ascii_lowercase();
    COLOR_NAMES.contains(&c.as_str())
        || (c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|h| h.is_ascii_hexdigit()))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StyleDef {
    pub class: String,
    pub color: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Debug)]
enum End {
    Eol,
    Lit(String),
}

#[derive(Clone, Debug)]
enum Rule {
    Region { class: usize, start: String, end: End, escape: Option<char>, multiline: bool },
    Keywords { class: usize, words: HashSet<String>, ignore_case: bool },
    Pattern { class: usize, re: Regex },
}

/// A highlighted byte range of one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub class: usize,
}

/// State carried from the end of one line to the next: the open region.
pub type LineState = Option<usize>;

#[derive(Clone, Debug)]
pub struct Syntax {
    pub name: String,
    pub extensions: Vec<String>,
    pub filenames: Vec<String>,
    pub shebangs: Vec<String>,
    pub styles: Vec<StyleDef>,
    classes: Vec<String>,
    rules: Vec<Rule>,
}

fn list(attr: Option<&str>) -> Vec<String> {
    attr.unwrap_or("")
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_bool(v: Option<&str>) -> bool {
    matches!(v, Some("true" | "yes" | "1"))
}

impl Syntax {
    /// Parses a rule file. Errors name the line of the offending element.
    pub fn from_xml(xml: &str) -> Result<Syntax, String> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| format!("XML: {e}"))?;
        let root = doc.root_element();
        let at = |n: roxmltree::Node| doc.text_pos_at(n.range().start).row;
        if root.tag_name().name() != "syntax" {
            return Err(format!("line {}: root element must be <syntax>", at(root)));
        }
        let name = root
            .attribute("name")
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| format!("line {}: <syntax> needs a name", at(root)))?
            .to_string();
        let mut syn = Syntax {
            name,
            extensions: list(root.attribute("extensions"))
                .into_iter()
                .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                .collect(),
            filenames: list(root.attribute("filenames")),
            shebangs: list(root.attribute("shebang")),
            styles: Vec::new(),
            classes: Vec::new(),
            rules: Vec::new(),
        };
        let mut nodes: Vec<roxmltree::Node> = Vec::new();
        for n in root.children().filter(|n| n.is_element()) {
            if n.tag_name().name() == "rules" {
                nodes.extend(n.children().filter(|c| c.is_element()));
            } else {
                nodes.push(n);
            }
        }
        for n in nodes {
            let line = at(n);
            let err = |m: &str| format!("line {line}: {m}");
            let tag = n.tag_name().name();
            if tag == "style" {
                let class = n.attribute("class").ok_or_else(|| err("<style> needs class"))?;
                let color = n.attribute("color").map(str::to_string);
                if let Some(c) = &color {
                    if !is_valid_color(c) {
                        return Err(err(&format!("unknown colour '{c}'")));
                    }
                }
                syn.styles.push(StyleDef {
                    class: class.to_string(),
                    color,
                    bold: parse_bool(n.attribute("bold")),
                    italic: parse_bool(n.attribute("italic")),
                    underline: parse_bool(n.attribute("underline")),
                });
                continue;
            }
            let class_name = n.attribute("class").ok_or_else(|| err(&format!("<{tag}> needs class")))?;
            let class = syn.class_id(class_name);
            let rule = match tag {
                "region" => {
                    let start = n.attribute("start").filter(|s| !s.is_empty());
                    let start = start.ok_or_else(|| err("<region> needs a non-empty start"))?;
                    let end = match n.attribute("end") {
                        None | Some("$") => End::Eol,
                        Some("") => return Err(err("<region> end must not be empty")),
                        Some(e) => End::Lit(e.to_string()),
                    };
                    let escape = match n.attribute("escape") {
                        None | Some("") => None,
                        Some(e) if e.chars().count() == 1 => e.chars().next(),
                        Some(_) => return Err(err("escape must be one character")),
                    };
                    Rule::Region {
                        class,
                        start: start.to_string(),
                        end,
                        escape,
                        multiline: parse_bool(n.attribute("multiline")),
                    }
                }
                "keywords" => {
                    let ignore_case = parse_bool(n.attribute("ignore-case"));
                    let words = n
                        .text()
                        .unwrap_or("")
                        .split_whitespace()
                        .map(|w| if ignore_case { w.to_lowercase() } else { w.to_string() })
                        .collect();
                    Rule::Keywords { class, words, ignore_case }
                }
                "pattern" => {
                    let src = n.attribute("regex").ok_or_else(|| err("<pattern> needs regex"))?;
                    let re = Regex::new(src).map_err(|e| err(&format!("bad regex: {e}")))?;
                    Rule::Pattern { class, re }
                }
                other => return Err(err(&format!("unknown element <{other}>"))),
            };
            syn.rules.push(rule);
        }
        Ok(syn)
    }

    fn class_id(&mut self, name: &str) -> usize {
        if let Some(i) = self.classes.iter().position(|c| c == name) {
            return i;
        }
        self.classes.push(name.to_string());
        self.classes.len() - 1
    }

    pub fn class_name(&self, id: usize) -> &str {
        self.classes.get(id).map(String::as_str).unwrap_or("")
    }

    /// The `<style>` entry for a class, if the file has one.
    pub fn style_for(&self, class: &str) -> Option<&StyleDef> {
        self.styles.iter().rev().find(|s| s.class == class)
    }

    /// Searches for the end of a region from byte `from`.
    /// Returns the end byte and whether the region closed on this line.
    fn region_end(end: &End, escape: Option<char>, line: &str, from: usize) -> (usize, bool) {
        let lit = match end {
            End::Eol => return (line.len(), true),
            End::Lit(l) => l,
        };
        let mut iter = line[from..].char_indices();
        while let Some((i, c)) = iter.next() {
            let at = from + i;
            if Some(c) == escape {
                iter.next();
                continue;
            }
            if line[at..].starts_with(lit.as_str()) {
                return (at + lit.len(), true);
            }
        }
        (line.len(), false)
    }

    /// Highlights one line given the state left by the previous line.
    pub fn highlight_line(&self, line: &str, state: LineState) -> (Vec<Span>, LineState) {
        let mut spans = Vec::new();
        let mut pos = 0;
        if let Some(ri) = state {
            if let Some(Rule::Region { class, end, escape, .. }) = self.rules.get(ri) {
                let (e, closed) = Self::region_end(end, *escape, line, 0);
                if e > 0 {
                    spans.push(Span { start: 0, end: e, class: *class });
                }
                if !closed {
                    return (spans, Some(ri));
                }
                pos = e;
            }
        }
        // Next match of each pattern rule at or after the position it was
        // last computed for, so every regex scans the line only a few times.
        let mut next: Vec<Option<(usize, usize)>> = vec![None; self.rules.len()];
        let mut computed_from: Vec<Option<usize>> = vec![None; self.rules.len()];
        'outer: while pos < line.len() {
            let word_start = pos == 0 || !line[..pos].chars().next_back().is_some_and(is_word_char);
            for (ri, rule) in self.rules.iter().enumerate() {
                match rule {
                    Rule::Region { class, start, end, escape, multiline } => {
                        if line[pos..].starts_with(start.as_str()) {
                            let (e, closed) = Self::region_end(end, *escape, line, pos + start.len());
                            spans.push(Span { start: pos, end: e, class: *class });
                            if !closed && *multiline {
                                return (spans, Some(ri));
                            }
                            pos = e;
                            continue 'outer;
                        }
                    }
                    Rule::Keywords { class, words, ignore_case } => {
                        if !word_start {
                            continue;
                        }
                        let len: usize = line[pos..]
                            .chars()
                            .take_while(|c| is_word_char(*c))
                            .map(char::len_utf8)
                            .sum();
                        if len == 0 {
                            continue;
                        }
                        let w = &line[pos..pos + len];
                        let hit = if *ignore_case { words.contains(&w.to_lowercase()) } else { words.contains(w) };
                        if hit {
                            spans.push(Span { start: pos, end: pos + len, class: *class });
                            pos += len;
                            continue 'outer;
                        }
                    }
                    Rule::Pattern { class, re } => {
                        let stale = match (next[ri], computed_from[ri]) {
                            (Some((s, _)), _) => s < pos,
                            (None, Some(_)) => false, // no further match on this line
                            (None, None) => true,
                        };
                        if stale {
                            next[ri] = re.find_at(line, pos).map(|m| (m.start(), m.end()));
                            computed_from[ri] = Some(pos);
                        }
                        if let Some((s, e)) = next[ri] {
                            if s == pos && e > pos {
                                spans.push(Span { start: s, end: e, class: *class });
                                pos = e;
                                continue 'outer;
                            }
                        }
                    }
                }
            }
            // Nothing matched: skip a whole word (so patterns such as numbers
            // do not fire inside identifiers) or a single other character.
            let c = line[pos..].chars().next().expect("pos < len");
            if is_word_char(c) {
                pos += line[pos..].chars().take_while(|c| is_word_char(*c)).map(char::len_utf8).sum::<usize>();
            } else {
                pos += c.len_utf8();
            }
        }
        (spans, None)
    }
}

/// The syntaxes known to the editor. Later entries win, so registered files
/// override the built-in ones.
#[derive(Clone, Debug, Default)]
pub struct SyntaxSet {
    list: Vec<Syntax>,
}

/// Built-in rule files, compiled into the binary.
pub const BUILTIN: &[(&str, &str)] = &[
    ("c.xml", include_str!("../syntax/c.xml")),
    ("cpp.xml", include_str!("../syntax/cpp.xml")),
    ("csharp.xml", include_str!("../syntax/csharp.xml")),
    ("objc.xml", include_str!("../syntax/objc.xml")),
    ("java.xml", include_str!("../syntax/java.xml")),
    ("kotlin.xml", include_str!("../syntax/kotlin.xml")),
    ("rust.xml", include_str!("../syntax/rust.xml")),
    ("zig.xml", include_str!("../syntax/zig.xml")),
    ("javascript.xml", include_str!("../syntax/javascript.xml")),
    ("typescript.xml", include_str!("../syntax/typescript.xml")),
    ("perl.xml", include_str!("../syntax/perl.xml")),
    ("go.xml", include_str!("../syntax/go.xml")),
    ("shell.xml", include_str!("../syntax/shell.xml")),
    ("python.xml", include_str!("../syntax/python.xml")),
    ("xml.xml", include_str!("../syntax/xml.xml")),
    ("html.xml", include_str!("../syntax/html.xml")),
    ("markdown.xml", include_str!("../syntax/markdown.xml")),
];

impl SyntaxSet {
    pub fn builtin() -> SyntaxSet {
        let list = BUILTIN
            .iter()
            .map(|(f, x)| Syntax::from_xml(x).unwrap_or_else(|e| panic!("built-in {f}: {e}")))
            .collect();
        SyntaxSet { list }
    }

    pub fn add(&mut self, s: Syntax) {
        self.list.push(s);
    }

    pub fn get(&self, i: usize) -> Option<&Syntax> {
        self.list.get(i)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Syntax> {
        self.list.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Picks a syntax by file name, then extension, then the `#!` line.
    pub fn detect(&self, path: Option<&str>, first_line: &str) -> Option<usize> {
        if let Some(p) = path {
            let file = p.rsplit(['/', '\\']).next().unwrap_or(p);
            if let Some(i) = self.list.iter().rposition(|s| s.filenames.iter().any(|f| f == file)) {
                return Some(i);
            }
            if let Some((_, ext)) = file.rsplit_once('.') {
                let ext = ext.to_ascii_lowercase();
                if let Some(i) = self.list.iter().rposition(|s| s.extensions.contains(&ext)) {
                    return Some(i);
                }
            }
        }
        let bang = first_line.strip_prefix("#!")?;
        let mut parts = bang.split_whitespace();
        let mut prog = parts.next()?.rsplit('/').next()?;
        if prog == "env" {
            prog = parts.find(|p| !p.starts_with('-'))?;
        }
        let prog = prog.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        self.list.iter().rposition(|s| s.shebangs.iter().any(|b| b == prog))
    }
}

/// Caches the state at the start of every line so that drawing a screen
/// does not re-highlight the file from the top.
#[derive(Clone, Debug, Default)]
pub struct Highlighter {
    key: Option<(usize, u64)>,
    states: Vec<LineState>,
}

impl Highlighter {
    /// Spans of `lines[i]` for syntax `id`; `version` must change whenever
    /// the text changes.
    pub fn line(&mut self, set: &SyntaxSet, id: usize, version: u64, lines: &[String], i: usize) -> Vec<Span> {
        let Some(syn) = set.get(id) else { return Vec::new() };
        if self.key != Some((id, version)) {
            self.key = Some((id, version));
            self.states.clear();
            self.states.push(None);
        }
        while self.states.len() <= i && self.states.len() <= lines.len() {
            let l = self.states.len() - 1;
            let (_, st) = syn.highlight_line(&lines[l], self.states[l]);
            self.states.push(st);
        }
        match lines.get(i) {
            Some(line) => syn.highlight_line(line, self.states[i]).0,
            None => Vec::new(),
        }
    }
}

/// Reads the reference file (`wmed_syntaxref.xml`): the list of registered
/// rule-file paths.
pub fn parse_references(xml: &str) -> Result<Vec<String>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "syntax-references" {
        return Err("root element must be <syntax-references>".into());
    }
    let mut out = Vec::new();
    for n in root.children().filter(|n| n.is_element()) {
        let row = doc.text_pos_at(n.range().start).row;
        if n.tag_name().name() != "syntax" {
            return Err(format!("line {row}: unexpected <{}>", n.tag_name().name()));
        }
        match n.attribute("path") {
            Some(p) if !p.trim().is_empty() => out.push(p.to_string()),
            _ => return Err(format!("line {row}: <syntax> needs a path")),
        }
    }
    Ok(out)
}

fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn write_references(paths: &[String]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- Syntax rule files registered with witmed. Relative paths are\n     \
         resolved against the directory witmed is started from. -->\n\
         <syntax-references>\n",
    );
    for p in paths {
        s.push_str(&format!("  <syntax path=\"{}\"/>\n", escape_attr(p)));
    }
    s.push_str("</syntax-references>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classes(syn: &Syntax, line: &str, st: LineState) -> (Vec<(String, String)>, LineState) {
        let (spans, st) = syn.highlight_line(line, st);
        let v = spans
            .iter()
            .map(|s| (line[s.start..s.end].to_string(), syn.class_name(s.class).to_string()))
            .collect();
        (v, st)
    }

    #[test]
    fn builtins_parse_and_detect() {
        let set = SyntaxSet::builtin();
        assert_eq!(set.len(), BUILTIN.len());
        let name = |p: Option<&str>, l: &str| set.detect(p, l).map(|i| set.get(i).unwrap().name.clone());
        assert_eq!(name(Some("src/main.rs"), "").as_deref(), Some("Rust"));
        assert_eq!(name(Some("a.TSX"), "").as_deref(), Some("TypeScript"));
        assert_eq!(name(Some("x.hpp"), "").as_deref(), Some("C++"));
        assert_eq!(name(None, "#!/usr/bin/env python3").as_deref(), Some("Python"));
        assert_eq!(name(Some("run"), "#!/bin/zsh").as_deref(), Some("Shell"));
        assert_eq!(name(Some(".bashrc"), "").as_deref(), Some("Shell"));
        assert_eq!(name(Some("notes.txt"), ""), None);
    }

    #[test]
    fn rust_line_and_multiline_comment() {
        let set = SyntaxSet::builtin();
        let rust = set.get(set.detect(Some("a.rs"), "").unwrap()).unwrap();
        let (v, st) = classes(rust, "let x1 = 42; // hi", None);
        assert_eq!(
            v,
            vec![
                ("let".into(), "keyword".into()),
                ("42".into(), "number".into()),
                ("// hi".into(), "comment".into())
            ]
        );
        assert_eq!(st, None);
        let (_, st) = classes(rust, "a /* open", None);
        assert!(st.is_some());
        let (v, st) = classes(rust, "still */ fn", st);
        assert_eq!(v[0], ("still */".into(), "comment".into()));
        assert_eq!(v[1], ("fn".into(), "keyword".into()));
        assert_eq!(st, None);
    }

    #[test]
    fn errors_name_the_line() {
        let e = Syntax::from_xml("<syntax name=\"x\">\n<pattern class=\"a\" regex=\"(\"/>\n</syntax>").unwrap_err();
        assert!(e.starts_with("line 2:"), "{e}");
        let e = Syntax::from_xml("<syntax name=\"x\">\n\n<style class=\"a\" color=\"puce\"/></syntax>").unwrap_err();
        assert!(e.starts_with("line 3:"), "{e}");
    }

    #[test]
    fn references_roundtrip() {
        let paths = vec!["syntax/lua.xml".to_string(), "C:\\x & y\\a.xml".to_string()];
        assert_eq!(parse_references(&write_references(&paths)).unwrap(), paths);
    }
}
