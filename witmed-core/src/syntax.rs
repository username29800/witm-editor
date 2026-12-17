//! Syntax highlighting: definitions read from XML, a line-based highlighter
//! that carries multi-line state (block comments, strings) between lines, and
//! the reference list format used by `wmed_syntaxref.xml`.
//!
//! # Definition format
//!
//! ```xml
//! <syntax name="Rust" extensions="rs" filenames="" word-chars="">
//!   <style class="macro" color="cyan" bold="false"/>
//!   <region class="comment" start="//"/>
//!   <region class="comment" start="/*" end="*/" multiline="true"/>
//!   <region class="string" start="&quot;" end="&quot;" escape="\" multiline="true"/>
//!   <keywords class="keyword" ignore-case="false">fn let mut</keywords>
//!   <pattern class="number" regex="\b[0-9]+\b"/>
//! </syntax>
//! ```
//!
//! At each position the rules are tried in document order and the first
//! match wins. A region without `end` runs to the end of the line.

use std::collections::HashSet;
use std::rc::Rc;

use regex::Regex;
use roxmltree::Node;

use crate::buffer::Document;

/// Colour names a `<style color="...">` may use, besides `#rrggbb`.
pub const COLOR_NAMES: &[&str] = &[
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "gray", "darkgray", "lightred",
    "lightgreen", "lightyellow", "lightblue", "lightmagenta", "lightcyan", "white",
];

pub fn is_valid_color(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    COLOR_NAMES.contains(&s.as_str())
        || (s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()))
}

#[derive(Debug)]
enum Rule {
    Region { class: usize, start: String, end: Option<String>, escape: Option<String>, multiline: bool },
    Keywords { class: usize, words: HashSet<String>, ignore_case: bool },
    Pattern { class: usize, regex: Regex },
}

/// A colour override from a `<style>` element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassStyle {
    pub color: Option<String>,
    pub bold: bool,
}

/// A highlighted byte range of one line; `class` indexes [`Syntax::classes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub class: usize,
}

/// State carried into the next line: the rule index of an open multi-line region.
pub type LineState = Option<usize>;

#[derive(Debug)]
pub struct Syntax {
    pub name: String,
    pub extensions: Vec<String>,
    pub filenames: Vec<String>,
    classes: Vec<String>,
    styles: Vec<Option<ClassStyle>>,
    rules: Vec<Rule>,
    word_chars: String,
}

fn split_list(s: Option<&str>, strip_dot: bool) -> Vec<String> {
    s.unwrap_or("")
        .split([' ', ',', ';', '\t', '\n'])
        .map(|t| if strip_dot { t.trim_start_matches('.') } else { t })
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn find_end(line: &str, from: usize, end: &str, escape: Option<&str>) -> Option<usize> {
    let mut j = from;
    while j < line.len() {
        let rest = &line[j..];
        if let Some(esc) = escape.filter(|e| rest.starts_with(e)) {
            j += esc.len();
            j += line[j..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if rest.starts_with(end) {
            return Some(j + end.len());
        }
        j += rest.chars().next().map_or(1, char::len_utf8);
    }
    None
}

impl Syntax {
    /// Parse a definition. Errors name the offending line of the XML.
    pub fn from_xml(xml: &str) -> Result<Syntax, String> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        let at = |n: Node| format!("line {}", doc.text_pos_at(n.range().start).row);
        let root = doc.root_element();
        if root.tag_name().name() != "syntax" {
            return Err(format!("{}: the root element must be <syntax>", at(root)));
        }
        let name = root
            .attribute("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or_else(|| format!("{}: <syntax> needs a name attribute", at(root)))?;
        let mut syn = Syntax {
            name: name.to_owned(),
            extensions: split_list(root.attribute("extensions"), true),
            filenames: split_list(root.attribute("filenames"), false),
            classes: Vec::new(),
            styles: Vec::new(),
            rules: Vec::new(),
            word_chars: root.attribute("word-chars").unwrap_or("").to_owned(),
        };

        for node in root.children().filter(Node::is_element) {
            let tag = node.tag_name().name();
            let here = at(node);
            if !matches!(tag, "region" | "keywords" | "pattern" | "style") {
                return Err(format!("{here}: unknown element <{tag}>"));
            }
            let attr = |name: &str| node.attribute(name).filter(|v| !v.is_empty());
            let flag = |name: &str| match node.attribute(name) {
                None | Some("false" | "no" | "0") => Ok(false),
                Some("true" | "yes" | "1") => Ok(true),
                Some(v) => Err(format!("{here}: {name}=\"{v}\" must be true or false")),
            };
            let class_name = attr("class").ok_or_else(|| format!("{here}: <{tag}> needs a class attribute"))?;
            let class = syn.class_id(class_name);
            match tag {
                "region" => {
                    let start = attr("start").ok_or_else(|| format!("{here}: <region> needs a start attribute"))?;
                    let end = attr("end").map(str::to_owned);
                    let multiline = flag("multiline")?;
                    if multiline && end.is_none() {
                        return Err(format!("{here}: a multiline region needs an end attribute"));
                    }
                    syn.rules.push(Rule::Region {
                        class,
                        start: start.to_owned(),
                        end,
                        escape: attr("escape").map(str::to_owned),
                        multiline,
                    });
                }
                "keywords" => {
                    let ignore_case = flag("ignore-case")?;
                    let text: String = node.descendants().filter(Node::is_text).filter_map(|n| n.text()).collect();
                    let words: HashSet<String> = text
                        .split_whitespace()
                        .map(|w| if ignore_case { w.to_lowercase() } else { w.to_owned() })
                        .collect();
                    if words.is_empty() {
                        return Err(format!("{here}: <keywords> lists no words"));
                    }
                    syn.rules.push(Rule::Keywords { class, words, ignore_case });
                }
                "pattern" => {
                    let src = attr("regex").ok_or_else(|| format!("{here}: <pattern> needs a regex attribute"))?;
                    let regex = Regex::new(src).map_err(|e| format!("{here}: bad regex: {e}"))?;
                    syn.rules.push(Rule::Pattern { class, regex });
                }
                "style" => {
                    let color = attr("color").map(str::to_owned);
                    if let Some(c) = color.as_deref().filter(|c| !is_valid_color(c)) {
                        return Err(format!(
                            "{here}: unknown color \"{c}\" (use #rrggbb or one of: {})",
                            COLOR_NAMES.join(", ")
                        ));
                    }
                    syn.styles[class] = Some(ClassStyle { color, bold: flag("bold")? });
                }
                _ => unreachable!("checked above"),
            }
        }
        if syn.rules.is_empty() {
            return Err(format!("{}: <syntax> has no rules", at(root)));
        }
        Ok(syn)
    }

    fn class_id(&mut self, name: &str) -> usize {
        if let Some(i) = self.classes.iter().position(|c| c == name) {
            return i;
        }
        self.classes.push(name.to_owned());
        self.styles.push(None);
        self.classes.len() - 1
    }

    /// Class names used by this syntax; [`Span::class`] indexes this list.
    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    /// The `<style>` override for a class, if the definition has one.
    pub fn style(&self, class: usize) -> Option<&ClassStyle> {
        self.styles.get(class).and_then(Option::as_ref)
    }

    /// Whether this syntax applies to a file path (by name, then extension).
    pub fn matches_path(&self, path: &str) -> bool {
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase();
        self.filenames.contains(&file)
            || file.rsplit_once('.').is_some_and(|(_, ext)| self.extensions.iter().any(|e| e == ext))
    }

    fn is_word(&self, c: char) -> bool {
        c.is_alphanumeric() || c == '_' || self.word_chars.contains(c)
    }

    /// Length in bytes of the word starting at `i`, if `i` starts one.
    fn word_at(&self, line: &str, i: usize) -> Option<usize> {
        let first = line[i..].chars().next()?;
        if !self.is_word(first) || line[..i].chars().next_back().is_some_and(|c| self.is_word(c)) {
            return None;
        }
        Some(line[i..].char_indices().find(|&(_, c)| !self.is_word(c)).map_or(line.len() - i, |(j, _)| j))
    }

    /// Highlight one line given the state left by the previous line.
    pub fn highlight_line(&self, line: &str, state: LineState) -> (Vec<Span>, LineState) {
        let mut spans = Vec::new();
        let mut push = |start: usize, end: usize, class: usize| {
            if end > start {
                spans.push(Span { start, end, class });
            }
        };
        let len = line.len();
        let mut i = 0;

        if let Some(ri) = state {
            if let Some(Rule::Region { class, end: Some(end), escape, .. }) = self.rules.get(ri) {
                match find_end(line, 0, end, escape.as_deref()) {
                    Some(e) => {
                        push(0, e, *class);
                        i = e;
                    }
                    None => {
                        push(0, len, *class);
                        return (spans, Some(ri));
                    }
                }
            }
        }

        // Cached next match of each pattern rule (leftmost match at or after a position).
        let mut next_match: Vec<Option<Option<(usize, usize)>>> = vec![None; self.rules.len()];
        'scan: while i < len {
            let rest = &line[i..];
            for (ri, rule) in self.rules.iter().enumerate() {
                match rule {
                    Rule::Region { class, start, end, escape, multiline } if rest.starts_with(start.as_str()) => {
                        let Some(end) = end else {
                            push(i, len, *class);
                            return (spans, None);
                        };
                        match find_end(line, i + start.len(), end, escape.as_deref()) {
                            Some(e) => {
                                push(i, e, *class);
                                i = e;
                                continue 'scan;
                            }
                            None => {
                                push(i, len, *class);
                                return (spans, multiline.then_some(ri));
                            }
                        }
                    }
                    Rule::Keywords { class, words, ignore_case } => {
                        if let Some(w) = self.word_at(line, i) {
                            let word = &line[i..i + w];
                            let hit = if *ignore_case { words.contains(&word.to_lowercase()) } else { words.contains(word) };
                            if hit {
                                push(i, i + w, *class);
                                i += w;
                                continue 'scan;
                            }
                        }
                    }
                    Rule::Pattern { class, regex } => {
                        let m = match next_match[ri] {
                            Some(m) if m.is_none_or(|(s, _)| s >= i) => m,
                            _ => {
                                let m = regex.find_at(line, i).map(|m| (m.start(), m.end()));
                                next_match[ri] = Some(m);
                                m
                            }
                        };
                        if let Some((s, e)) = m.filter(|&(s, e)| s == i && e > s) {
                            push(s, e, *class);
                            i = e;
                            continue 'scan;
                        }
                    }
                    Rule::Region { .. } => {}
                }
            }
            // Nothing matched here: skip a whole word (so rules never start
            // inside an identifier) or one character.
            i += self.word_at(line, i).unwrap_or_else(|| rest.chars().next().map_or(1, char::len_utf8));
        }
        (spans, None)
    }
}

/// Built-in definitions, stored as XML like user-registered ones.
pub const BUILTIN: &[(&str, &str)] = &[
    ("rust.xml", include_str!("../syntax/rust.xml")),
    ("c.xml", include_str!("../syntax/c.xml")),
    ("python.xml", include_str!("../syntax/python.xml")),
    ("json.xml", include_str!("../syntax/json.xml")),
    ("toml.xml", include_str!("../syntax/toml.xml")),
    ("xml.xml", include_str!("../syntax/xml.xml")),
    ("markdown.xml", include_str!("../syntax/markdown.xml")),
];

/// Known syntaxes. Later entries win, so registered files override built-ins.
#[derive(Default, Debug)]
pub struct SyntaxSet {
    list: Vec<Rc<Syntax>>,
}

impl SyntaxSet {
    /// The built-in definitions. They are covered by tests, so a parse
    /// failure here is a bug; such an entry is skipped rather than panicking.
    pub fn builtin() -> Self {
        let mut set = SyntaxSet::default();
        for (_, xml) in BUILTIN {
            if let Ok(s) = Syntax::from_xml(xml) {
                set.add(s);
            }
        }
        set
    }

    pub fn add(&mut self, s: Syntax) {
        self.list.push(Rc::new(s));
    }

    pub fn iter(&self) -> impl Iterator<Item = &Rc<Syntax>> {
        self.list.iter()
    }

    pub fn for_path(&self, path: &str) -> Option<Rc<Syntax>> {
        self.list.iter().rev().find(|s| s.matches_path(path)).cloned()
    }
}

/// Caches per-line start states so only changed documents are rescanned.
#[derive(Debug)]
pub struct Highlighter {
    pub syntax: Rc<Syntax>,
    states: Vec<LineState>,
    version: Option<u64>,
}

impl Highlighter {
    pub fn new(syntax: Rc<Syntax>) -> Self {
        Highlighter { syntax, states: vec![None], version: None }
    }

    /// Spans for `line`; `version` is [`crate::Editor::doc_version`].
    pub fn line(&mut self, doc: &Document, version: u64, line: usize) -> Vec<Span> {
        if self.version != Some(version) {
            self.states.truncate(1);
            self.version = Some(version);
        }
        while self.states.len() <= line {
            let l = self.states.len() - 1;
            let (_, next) = self.syntax.highlight_line(doc.line(l), self.states[l]);
            self.states.push(next);
        }
        self.syntax.highlight_line(doc.line(line), self.states[line]).0
    }
}

// ------------------------------------------------------- reference list file

fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Read the paths listed in a `wmed_syntaxref.xml` document.
pub fn parse_references(xml: &str) -> Result<Vec<String>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if root.tag_name().name() != "syntax-references" {
        return Err("the root element must be <syntax-references>".into());
    }
    root.children()
        .filter(Node::is_element)
        .map(|n| {
            let row = doc.text_pos_at(n.range().start).row;
            match (n.tag_name().name(), n.attribute("path").filter(|p| !p.is_empty())) {
                ("syntax", Some(p)) => Ok(p.to_owned()),
                ("syntax", None) => Err(format!("line {row}: <syntax> needs a path attribute")),
                (other, _) => Err(format!("line {row}: unknown element <{other}>")),
            }
        })
        .collect()
}

/// Write a `wmed_syntaxref.xml` document listing `paths`.
pub fn write_references(paths: &[String]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- Syntax definitions registered with witmed (see its register-syntax option). -->\n\
         <syntax-references>\n",
    );
    for p in paths {
        out.push_str(&format!("  <syntax path=\"{}\"/>\n", escape_attr(p)));
    }
    out.push_str("</syntax-references>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<syntax name="Demo" extensions=".dm, demo" filenames="Demofile">
        <style class="keyword" color="lightmagenta" bold="true"/>
        <region class="comment" start="//"/>
        <region class="comment" start="/*" end="*/" multiline="true"/>
        <region class="string" start="&quot;" end="&quot;" escape="\"/>
        <keywords class="keyword">let fn</keywords>
        <pattern class="number" regex="\b[0-9]+\b"/>
    </syntax>"#;

    fn classes(s: &Syntax, line: &str, state: LineState) -> (Vec<(String, String)>, LineState) {
        let (spans, next) = s.highlight_line(line, state);
        let named = spans.iter().map(|sp| (line[sp.start..sp.end].to_owned(), s.classes()[sp.class].clone())).collect();
        (named, next)
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn highlights_rules_in_order() {
        let s = Syntax::from_xml(SAMPLE).unwrap();
        let (got, state) = classes(&s, r#"let letter = "a\"b" + 42; // fn"#, None);
        assert_eq!(
            got,
            pairs(&[("let", "keyword"), (r#""a\"b""#, "string"), ("42", "number"), ("// fn", "comment")])
        );
        assert_eq!(state, None);
        assert_eq!(s.style(0), Some(&ClassStyle { color: Some("lightmagenta".into()), bold: true }));
    }

    #[test]
    fn multiline_region_carries_state() {
        let s = Syntax::from_xml(SAMPLE).unwrap();
        let (got, state) = classes(&s, "x /* open", None);
        assert_eq!(got, pairs(&[("/* open", "comment")]));
        let (got, state2) = classes(&s, "still let", state);
        assert_eq!(got, pairs(&[("still let", "comment")]));
        let (got, state3) = classes(&s, "end */ let 7", state2);
        assert_eq!(got, pairs(&[("end */", "comment"), ("let", "keyword"), ("7", "number")]));
        assert_eq!(state3, None);
        // A single-line string left open does not leak into the next line.
        let (_, st) = classes(&s, r#""unterminated"#, None);
        assert_eq!(st, None);
    }

    #[test]
    fn keywords_and_numbers_need_word_boundaries() {
        let s = Syntax::from_xml(SAMPLE).unwrap();
        let (got, _) = classes(&s, "lets x1 fn_ 한let", None);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn matches_paths() {
        let s = Syntax::from_xml(SAMPLE).unwrap();
        assert!(s.matches_path("src/a.DM"));
        assert!(s.matches_path(r"C:\x\b.demo"));
        assert!(s.matches_path("dir/demofile"));
        assert!(!s.matches_path("a.rs"));
    }

    #[test]
    fn reports_errors_with_lines() {
        let bad = "<syntax name=\"x\">\n<pattern class=\"n\" regex=\"(\"/>\n</syntax>";
        assert!(Syntax::from_xml(bad).unwrap_err().starts_with("line 2: bad regex"));
        let bad = "<syntax name=\"x\">\n<keyword class=\"k\">a</keyword>\n</syntax>";
        assert_eq!(Syntax::from_xml(bad).unwrap_err(), "line 2: unknown element <keyword>");
        let bad = "<syntax name=\"x\"><style class=\"k\" color=\"pink\"/><keywords class=\"k\">a</keywords></syntax>";
        assert!(Syntax::from_xml(bad).unwrap_err().contains("unknown color \"pink\""));
        assert!(Syntax::from_xml("<syntax>").is_err());
        assert!(Syntax::from_xml("<syntax name=\"x\"/>").unwrap_err().contains("no rules"));
    }

    #[test]
    fn builtins_parse_and_cover_extensions() {
        for (file, xml) in BUILTIN {
            Syntax::from_xml(xml).unwrap_or_else(|e| panic!("{file}: {e}"));
        }
        let set = SyntaxSet::builtin();
        assert_eq!(set.iter().count(), BUILTIN.len());
        for (path, name) in [("a.rs", "Rust"), ("a.hpp", "C/C++"), ("a.py", "Python"), ("a.json", "JSON"),
            ("Cargo.toml", "TOML"), ("a.svg", "XML/HTML"), ("README.md", "Markdown")]
        {
            assert_eq!(set.for_path(path).map(|s| s.name.clone()).as_deref(), Some(name), "{path}");
        }
        assert!(set.for_path("notes.txt").is_none());
    }

    #[test]
    fn later_syntax_overrides() {
        let mut set = SyntaxSet::builtin();
        set.add(Syntax::from_xml(r#"<syntax name="MyRust" extensions="rs"><keywords class="k">x</keywords></syntax>"#).unwrap());
        assert_eq!(set.for_path("a.rs").unwrap().name, "MyRust");
    }

    #[test]
    fn highlighter_tracks_state_and_versions() {
        let s = Rc::new(Syntax::from_xml(SAMPLE).unwrap());
        let mut h = Highlighter::new(s.clone());
        let doc = Document::parse("/*\nlet\n*/ let\n");
        assert_eq!(h.line(&doc, 1, 1)[0].class, 1); // still inside the comment
        let doc2 = Document::parse("x\nlet\n");
        let spans = h.line(&doc2, 2, 1);
        assert_eq!(s.classes()[spans[0].class], "keyword");
    }

    #[test]
    fn reference_file_roundtrip() {
        let paths = vec!["syntax/lua.xml".to_owned(), r#"C:\a&b\"q".xml"#.to_owned()];
        let xml = write_references(&paths);
        assert_eq!(parse_references(&xml).unwrap(), paths);
        assert!(parse_references("<syntax-references><syntax/></syntax-references>").is_err());
        assert!(parse_references("<other/>").is_err());
    }
}
