//! Grapheme and word helpers. Columns everywhere in witmed are grapheme
//! indices, so a Hangul syllable or an emoji counts as one column.

use unicode_segmentation::UnicodeSegmentation;

/// Number of graphemes in `s`.
pub fn glen(s: &str) -> usize {
    s.graphemes(true).count()
}

/// Byte offset of grapheme `g` (or `s.len()` past the end).
pub fn gbyte(s: &str, g: usize) -> usize {
    s.grapheme_indices(true)
        .nth(g)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

/// Slice of `s` from grapheme `a` to grapheme `b` (end exclusive).
pub fn gslice(s: &str, a: usize, b: usize) -> &str {
    let x = gbyte(s, a);
    let y = gbyte(s, b).max(x);
    &s[x..y]
}

/// Grapheme column of byte offset `byte` (rounded down to a grapheme start).
pub fn gcol(s: &str, byte: usize) -> usize {
    s.grapheme_indices(true).take_while(|(i, _)| *i < byte).count()
}

/// Characters that make up a word: letters and digits of any script
/// (ASCII `A-Z a-z 0-9` included) and `_`. Everything else (whitespace,
/// punctuation, symbols) separates words.
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_word_grapheme(g: &str) -> bool {
    g.chars().next().is_some_and(is_word_char)
}

/// Words of `s` as grapheme spans `(start, end)`, end exclusive.
pub fn word_spans(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    let mut n = 0;
    for (i, g) in s.graphemes(true).enumerate() {
        match (is_word_grapheme(g), start) {
            (true, None) => start = Some(i),
            (false, Some(st)) => {
                out.push((st, i));
                start = None;
            }
            _ => {}
        }
        n = i + 1;
    }
    if let Some(st) = start {
        out.push((st, n));
    }
    out
}

/// Words of `s` with their byte offsets.
pub fn words_with_offsets(s: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        match (is_word_char(c), start) {
            (true, None) => start = Some(i),
            (false, Some(st)) => {
                out.push((st, &s[st..i]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(st) = start {
        out.push((st, &s[st..]));
    }
    out
}

/// Words of `s`.
pub fn words(s: &str) -> Vec<&str> {
    words_with_offsets(s).into_iter().map(|(_, w)| w).collect()
}

/// The part of a word that ends at grapheme column `col`:
/// returns its start column and text (empty when `col` is not after a word char).
pub fn word_prefix(s: &str, col: usize) -> (usize, &str) {
    let gs: Vec<&str> = s.graphemes(true).take(col).collect();
    let mut start = gs.len();
    while start > 0 && is_word_grapheme(gs[start - 1]) {
        start -= 1;
    }
    (start, gslice(s, start, gs.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_split_on_punctuation() {
        assert_eq!(words("foo.bar(baz_1, 한글)"), vec!["foo", "bar", "baz_1", "한글"]);
        assert_eq!(word_spans("a-bc d"), vec![(0, 1), (2, 4), (5, 6)]);
    }

    #[test]
    fn prefix_before_cursor() {
        assert_eq!(word_prefix("let abc", 6), (4, "ab"));
        assert_eq!(word_prefix("x.", 2), (2, ""));
    }

    #[test]
    fn grapheme_columns() {
        let s = "a한b";
        assert_eq!(glen(s), 3);
        assert_eq!(gslice(s, 1, 2), "한");
        assert_eq!(gcol(s, gbyte(s, 2)), 2);
    }
}
