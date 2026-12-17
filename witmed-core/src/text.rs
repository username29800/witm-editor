//! Grapheme and word helpers. Columns everywhere in the core are grapheme indices.

use unicode_segmentation::UnicodeSegmentation;

/// Number of grapheme clusters in `s`.
pub fn glen(s: &str) -> usize {
    s.graphemes(true).count()
}

/// Byte offset of grapheme index `g` (or `s.len()` past the end).
pub fn gbyte(s: &str, g: usize) -> usize {
    s.grapheme_indices(true)
        .nth(g)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

/// Slice of `s` between grapheme indices `a..b`.
pub fn gslice(s: &str, a: usize, b: usize) -> &str {
    &s[gbyte(s, a)..gbyte(s, b)]
}

/// Word separators per spec: ASCII space, tab and line endings.
pub fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// Whitespace-separated words of `s`.
pub fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_ws).filter(|w| !w.is_empty())
}

/// Words of a single line with their grapheme spans `(start, end, word)`.
pub fn word_spans(line: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut start: Option<(usize, usize)> = None; // (grapheme idx, byte idx)
    let mut gi = 0;
    for (bi, g) in line.grapheme_indices(true) {
        let ws = g.chars().all(is_ws);
        match (ws, start) {
            (false, None) => start = Some((gi, bi)),
            (true, Some((sg, sb))) => {
                out.push((sg, gi, &line[sb..bi]));
                start = None;
            }
            _ => {}
        }
        gi += 1;
    }
    if let Some((sg, sb)) = start {
        out.push((sg, gi, &line[sb..]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans() {
        let v = word_spans("  ab\tcd. 한글");
        assert_eq!(v, vec![(2, 4, "ab"), (5, 8, "cd."), (9, 11, "한글")]);
    }

    #[test]
    fn slicing() {
        assert_eq!(gslice("가나다라", 1, 3), "나다");
        assert_eq!(glen("e\u{301}x"), 2);
    }
}
