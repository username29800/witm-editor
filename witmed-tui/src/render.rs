//! Drawing: document viewport, window overlay, prompt, completion popup,
//! button bar and status line.

use std::collections::HashSet;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::Frame;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use witmed_core::syntax::{Highlighter, Span, Syntax};
use witmed_core::{BarAction, Editor, Mode, Phase, Pos, UiState};

use crate::app::{App, BarPos, Hit};

const TAB: usize = 4;
const SIDE_BAR_WIDTH: u16 = 16;

fn gw(g: &str) -> usize {
    if g == "\t" { TAB } else { g.width() }
}

fn disp(g: &str) -> &str {
    if g == "\t" { "    " } else { g }
}

fn swidth(s: &str) -> usize {
    s.graphemes(true).map(gw).sum()
}

fn window_style() -> Style {
    Style::default().bg(Color::Blue).fg(Color::White)
}

/// Default colours for the common class names; other classes stay plain
/// unless the definition gives them a `<style>`.
fn default_class_style(class: &str) -> Style {
    let fg = |c| Style::default().fg(c);
    match class {
        "keyword" => fg(Color::LightMagenta),
        "type" => fg(Color::LightCyan),
        "string" => fg(Color::LightGreen),
        "comment" => fg(Color::DarkGray),
        "number" | "constant" => fg(Color::LightYellow),
        "function" | "link" | "tag" => fg(Color::LightBlue),
        "attribute" | "macro" | "preproc" => fg(Color::Cyan),
        "property" => fg(Color::Yellow),
        "heading" => fg(Color::Yellow).add_modifier(Modifier::BOLD),
        "emphasis" => Style::default().add_modifier(Modifier::BOLD),
        _ => Style::default(),
    }
}

fn parse_color(s: &str) -> Option<Color> {
    let s = s.to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#').filter(|h| h.len() == 6) {
        let v = u32::from_str_radix(hex, 16).ok()?;
        return Some(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
    }
    Some(match s.as_str() {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" => Color::Gray,
        "darkgray" => Color::DarkGray,
        "lightred" => Color::LightRed,
        "lightgreen" => Color::LightGreen,
        "lightyellow" => Color::LightYellow,
        "lightblue" => Color::LightBlue,
        "lightmagenta" => Color::LightMagenta,
        "lightcyan" => Color::LightCyan,
        "white" => Color::White,
        _ => return None,
    })
}

/// Style per class index of a syntax, with its `<style>` overrides applied.
fn class_styles(syntax: &Syntax) -> Vec<Style> {
    (0..syntax.classes().len())
        .map(|i| {
            let mut st = default_class_style(&syntax.classes()[i]);
            if let Some(cs) = syntax.style(i) {
                if let Some(c) = cs.color.as_deref().and_then(parse_color) {
                    st = st.fg(c);
                }
                st = if cs.bold { st.add_modifier(Modifier::BOLD) } else { st.remove_modifier(Modifier::BOLD) };
            }
            st
        })
        .collect()
}

fn span_at(spans: &[Span], byte: usize) -> Option<&Span> {
    let i = spans.partition_point(|s| s.end <= byte);
    spans.get(i).filter(|s| s.start <= byte)
}

/// Visual rows `(start, end)` in grapheme indices for one line.
fn rows_for(gs: &[&str], width: usize, wrap: bool, hcol: usize) -> Vec<(usize, usize)> {
    if !wrap {
        return vec![(hcol.min(gs.len()), gs.len())];
    }
    let mut rows = Vec::new();
    let (mut start, mut acc) = (0, 0);
    for (i, g) in gs.iter().enumerate() {
        let w = gw(g);
        if acc + w > width && i > start {
            rows.push((start, i));
            start = i;
            acc = 0;
        }
        acc += w;
    }
    rows.push((start, gs.len()));
    rows
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    if area.width < SIDE_BAR_WIDTH + 8 || area.height < 5 {
        return;
    }
    let status = Rect::new(area.x, area.bottom() - 1, area.width, 1);
    let rest = Rect::new(area.x, area.y, area.width, area.height - 1);
    let (bar, doc) = split_bar(rest, app.bar_pos);
    app.hits.clear();
    let cursor = {
        let buf = f.buffer_mut();
        scroll_to_cursor(app, doc.width as usize, doc.height as usize);
        app.refresh_syntax();
        // Highlighting belongs to navigation mode (also under a window opened
        // from it); delete/duplicate modes keep plain text so marks stand out.
        let highlight = if app.ed.mode == Mode::Navigate { app.highlighter.as_mut() } else { None };
        let doc_cursor = draw_doc(buf, doc, &app.ed, app.top, app.hcol, highlight);
        let overlay_cursor = draw_overlays(buf, doc, app, doc_cursor);
        draw_bar(buf, bar, app);
        draw_status(buf, status, app);
        overlay_cursor.or(doc_cursor)
    };
    if let Some((x, y)) = cursor {
        f.set_cursor_position((x, y));
    }
}

fn split_bar(r: Rect, pos: BarPos) -> (Rect, Rect) {
    let bw = SIDE_BAR_WIDTH;
    match pos {
        BarPos::Top => (Rect::new(r.x, r.y, r.width, 1), Rect::new(r.x, r.y + 1, r.width, r.height - 1)),
        BarPos::Bottom => (
            Rect::new(r.x, r.bottom() - 1, r.width, 1),
            Rect::new(r.x, r.y, r.width, r.height - 1),
        ),
        BarPos::Left => (Rect::new(r.x, r.y, bw, r.height), Rect::new(r.x + bw, r.y, r.width - bw, r.height)),
        BarPos::Right => (
            Rect::new(r.right() - bw, r.y, bw, r.height),
            Rect::new(r.x, r.y, r.width - bw, r.height),
        ),
    }
}

fn scroll_to_cursor(app: &mut App, width: usize, height: usize) {
    let ed = &app.ed;
    let c = ed.cursor;
    let mut top = app.top.min(c.line);
    let mut hcol = app.hcol;
    let graphemes = |l: usize| ed.doc.line(l).graphemes(true).collect::<Vec<_>>();
    if ed.wrap {
        hcol = 0;
        loop {
            let mut rows = 0;
            for l in top..c.line {
                rows += rows_for(&graphemes(l), width, true, 0).len();
            }
            let cr = rows_for(&graphemes(c.line), width, true, 0);
            let idx = cr.iter().position(|&(s, e)| c.col >= s && c.col < e).unwrap_or(cr.len() - 1);
            rows += idx + 1;
            if rows <= height || top >= c.line {
                break;
            }
            top += 1;
        }
    } else {
        if c.line >= top + height {
            top = c.line + 1 - height;
        }
        let gs = graphemes(c.line);
        if gs.is_empty() {
            hcol = 0;
        } else {
            hcol = hcol.min(c.col);
            let end = c.col.min(gs.len() - 1);
            while hcol < end && gs[hcol..=end].iter().map(|g| gw(g)).sum::<usize>() > width.saturating_sub(1) {
                hcol += 1;
            }
        }
    }
    app.top = top;
    app.hcol = hcol;
}

fn draw_doc(
    buf: &mut Buffer,
    area: Rect,
    ed: &Editor,
    top: usize,
    hcol: usize,
    mut highlight: Option<&mut Highlighter>,
) -> Option<(u16, u16)> {
    let width = area.width as usize;
    let styles = highlight.as_ref().map(|h| class_styles(&h.syntax)).unwrap_or_default();
    let targets: HashSet<Pos> = if ed.mode == Mode::Duplicate {
        ed.duplicate_targets().into_iter().collect()
    } else {
        HashSet::new()
    };
    let marker = Style::default().bg(Color::Magenta).fg(Color::White);
    let found = Style::default().bg(Color::Yellow).fg(Color::Black);
    let mut cursor = None;
    let mut y = area.y;
    let mut l = top;
    while l < ed.doc.line_count() && y < area.bottom() {
        let (offsets, gs): (Vec<usize>, Vec<&str>) = ed.doc.line(l).grapheme_indices(true).unzip();
        let rows = rows_for(&gs, width, ed.wrap, hcol);
        let spans = match highlight.as_deref_mut() {
            Some(h) => h.line(&ed.doc, ed.doc_version(), l),
            None => Vec::new(),
        };
        let base = if ed.mode == Mode::Delete && ed.delete_marks.contains(&l) {
            Style::default().bg(Color::Red).fg(Color::White)
        } else {
            Style::default()
        };
        for (ri, &(s, e)) in rows.iter().enumerate() {
            if y >= area.bottom() {
                break;
            }
            buf.set_style(Rect::new(area.x, y, area.width, 1), base);
            let mut x = area.x;
            for (gi, g) in gs.iter().enumerate().take(e).skip(s) {
                let w = gw(g) as u16;
                if x + w > area.right() {
                    break;
                }
                let p = Pos::new(l, gi);
                let mut st = base;
                if let Some(sp) = span_at(&spans, offsets[gi]) {
                    st = st.patch(styles[sp.class]);
                }
                if ed.search_highlight.is_some_and(|(a, b)| p >= a && p < b) {
                    st = found;
                }
                if targets.contains(&p) {
                    st = marker;
                }
                if p == ed.cursor {
                    cursor = Some((x, y));
                }
                buf.set_stringn(x, y, disp(g), w as usize, st);
                x += w;
            }
            if ri + 1 == rows.len() {
                if targets.contains(&Pos::new(l, gs.len())) && x < area.right() {
                    buf.set_string(x, y, " ", marker);
                }
                if cursor.is_none() && ed.cursor.line == l && ed.cursor.col >= e {
                    cursor = Some((x.min(area.right() - 1), y));
                }
            }
            y += 1;
        }
        l += 1;
    }
    while y < area.bottom() {
        buf.set_string(area.x, y, "~", Style::default().fg(Color::DarkGray));
        y += 1;
    }
    cursor
}

/// Place a `w`×`h` box with its top-left corner on the anchor, flipping to
/// another corner when it would leave `area`.
fn place(area: Rect, (cx, cy): (u16, u16), w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    let x = if cx + w <= area.right() { cx } else { (cx + 1).saturating_sub(w).max(area.x) };
    let y = if cy + h <= area.bottom() { cy } else { (cy + 1).saturating_sub(h).max(area.y) };
    Rect::new(x, y, w, h)
}

fn draw_box(buf: &mut Buffer, r: Rect, fill: Style, border: Style) {
    for y in r.y..r.bottom() {
        buf.set_string(r.x, y, " ".repeat(r.width as usize), fill);
    }
    if r.width < 2 || r.height < 2 {
        return;
    }
    let inner = (r.width - 2) as usize;
    buf.set_string(r.x, r.y, format!("┌{}┐", "─".repeat(inner)), border);
    buf.set_string(r.x, r.bottom() - 1, format!("└{}┘", "─".repeat(inner)), border);
    for y in r.y + 1..r.bottom() - 1 {
        buf.set_string(r.x, y, "│", border);
        buf.set_string(r.right() - 1, y, "│", border);
    }
}

/// Draw one line of text into a row starting at grapheme `from`; returns the
/// x of grapheme `mark` if it was drawn (or of the end when `mark` == len).
#[allow(clippy::too_many_arguments)]
fn draw_row(buf: &mut Buffer, x0: u16, y: u16, width: u16, text: &str, from: usize, mark: Option<usize>, st: Style) -> Option<u16> {
    let mut x = x0;
    let mut at = None;
    let gs: Vec<&str> = text.graphemes(true).collect();
    for (i, g) in gs.iter().enumerate().skip(from) {
        let w = gw(g) as u16;
        if x + w > x0 + width {
            break;
        }
        if mark == Some(i) {
            at = Some(x);
        }
        buf.set_stringn(x, y, disp(g), w as usize, st);
        x += w;
    }
    if mark == Some(gs.len()) && x < x0 + width {
        at = Some(x);
    }
    at
}

fn draw_overlays(buf: &mut Buffer, area: Rect, app: &mut App, doc_cursor: Option<(u16, u16)>) -> Option<(u16, u16)> {
    let anchor = doc_cursor.unwrap_or((area.x, area.y));
    let border = Style::default().bg(Color::Blue).fg(Color::Yellow).add_modifier(Modifier::BOLD);
    let prompt_style = Style::default().bg(Color::Yellow).fg(Color::Black);

    let visible_window = app.ed.window.as_ref().filter(|w| w.phase != Phase::Searching).is_some();
    if !visible_window {
        app.win_top = 0;
        app.win_hcol = 0;
        // A prompt outside a window (repeat count) gets a one-line box at the cursor.
        let p = app.ed.prompt.as_ref()?;
        let text = format!("{}: {}", p.label, p.input);
        let w = (swidth(&text) as u16 + 3).clamp(20, area.width);
        let r = place(area, anchor, w, 3);
        draw_box(buf, r, prompt_style, prompt_style);
        buf.set_stringn(r.x + 1, r.y + 1, &text, (r.width - 2) as usize, prompt_style);
        return Some(((r.x + 1 + swidth(&text) as u16).min(r.right() - 2), r.y + 1));
    }

    let (cfg_w, cfg_h) = (app.ed.config.width, app.ed.config.height);
    let rect = place(area, anchor, cfg_w + 2, cfg_h + 2);
    let inner = Rect::new(rect.x + 1, rect.y + 1, rect.width.saturating_sub(2), rect.height.saturating_sub(2));
    if inner.width == 0 || inner.height == 0 {
        return None;
    }

    // Keep the window cursor in view.
    {
        let w = app.ed.window.as_ref().expect("visible window");
        let cur = w.cur;
        app.win_top = app.win_top.min(cur.line);
        if cur.line >= app.win_top + inner.height as usize {
            app.win_top = cur.line + 1 - inner.height as usize;
        }
        let gs: Vec<&str> = w.lines[cur.line].graphemes(true).collect();
        app.win_hcol = app.win_hcol.min(cur.col);
        while app.win_hcol < cur.col
            && gs[app.win_hcol..cur.col].iter().map(|g| gw(g)).sum::<usize>() >= inner.width as usize
        {
            app.win_hcol += 1;
        }
    }

    let ed = &app.ed;
    let w = ed.window.as_ref().expect("visible window");
    draw_box(buf, rect, window_style(), border);
    let l = ed.lang;
    let title = match (w.phase, w.from_duplicate) {
        (Phase::Active, false) => l.pick(" window · input ", " 창 · 입력 "),
        (Phase::Active, true) => l.pick(" window · input [dup] ", " 창 · 입력 [복제] "),
        (_, false) => l.pick(" window · waiting ", " 창 · 대기 "),
        (_, true) => l.pick(" window · waiting [dup] ", " 창 · 대기 [복제] "),
    };
    buf.set_stringn(rect.x + 1, rect.y, title, inner.width as usize, border);
    let esc = format!(" esc:{} ", ed.config.escape);
    let esc_w = swidth(&esc) as u16;
    if esc_w + swidth(title) as u16 + 2 < rect.width {
        buf.set_string(rect.right() - 1 - esc_w, rect.y, &esc, border);
    }

    let mut cursor = None;
    if let Some(sel) = ed.snippet_menu {
        if ed.snippets.is_empty() {
            let empty = l.pick("(no snippets)", "(스니펫 없음)");
            buf.set_stringn(inner.x, inner.y, empty, inner.width as usize, window_style());
        }
        let first = sel.saturating_sub(inner.height as usize - 1);
        for (row, (name, body)) in ed.snippets.iter().enumerate().skip(first).take(inner.height as usize) {
            let st = if row == sel { window_style().add_modifier(Modifier::REVERSED) } else { window_style() };
            let preview = body.lines().next().unwrap_or("");
            let line = format!("{name} — {preview}");
            let y = inner.y + (row - first) as u16;
            buf.set_string(inner.x, y, " ".repeat(inner.width as usize), st);
            buf.set_stringn(inner.x, y, &line, inner.width as usize, st);
        }
    } else {
        for (row, li) in (app.win_top..w.lines.len()).enumerate().take(inner.height as usize) {
            let y = inner.y + row as u16;
            let mark = (li == w.cur.line).then_some(w.cur.col);
            let hcol = if li == w.cur.line { app.win_hcol } else { 0 };
            let at = draw_row(buf, inner.x, y, inner.width, &w.lines[li], hcol, mark, window_style());
            if w.phase == Phase::Active {
                if let Some(x) = at {
                    cursor = Some((x, y));
                }
            }
        }
        if w.phase == Phase::Active && cursor.is_none() {
            cursor = Some((inner.right() - 1, inner.y));
        }
    }

    // Completion popup next to the window cursor.
    if let (Some((cx, cy)), false) = (cursor, w.completion.items.is_empty()) {
        let items = &w.completion.items;
        let pw = (items.iter().map(|s| swidth(s)).max().unwrap_or(0) as u16 + 2).min(area.width);
        let ph = (items.len() as u16).min(area.height);
        let y = if cy + 1 + ph <= area.bottom() { cy + 1 } else { cy.saturating_sub(ph).max(area.y) };
        let x = cx.min(area.right().saturating_sub(pw));
        for (i, item) in items.iter().enumerate().take(ph as usize) {
            let st = if w.completion.selected == Some(i) {
                Style::default().bg(Color::White).fg(Color::Black).add_modifier(Modifier::BOLD)
            } else {
                Style::default().bg(Color::Cyan).fg(Color::Black)
            };
            let yy = y + i as u16;
            buf.set_string(x, yy, " ".repeat(pw as usize), st);
            buf.set_stringn(x + 1, yy, item, pw.saturating_sub(2) as usize, st);
        }
    }

    // Prompt overlays the window's top row.
    if let Some(p) = &ed.prompt {
        let text = format!("{}: {}", p.label, p.input);
        buf.set_string(inner.x, inner.y, " ".repeat(inner.width as usize), prompt_style);
        buf.set_stringn(inner.x, inner.y, &text, inner.width as usize, prompt_style);
        cursor = Some(((inner.x + swidth(&text) as u16).min(inner.right() - 1), inner.y));
    }
    cursor
}

fn draw_bar(buf: &mut Buffer, r: Rect, app: &mut App) {
    let items = app.ed.bar_items();
    let bg = Style::default().bg(Color::Black).fg(Color::Gray);
    let ctrl = Style::default().bg(Color::DarkGray).fg(Color::White).add_modifier(Modifier::BOLD);
    let on = Style::default().bg(Color::Gray).fg(Color::Black);
    let off = Style::default().bg(Color::Black).fg(Color::DarkGray);
    let latched = Style::default().bg(Color::Yellow).fg(Color::Black).add_modifier(Modifier::BOLD);
    buf.set_style(r, bg);
    for y in r.y..r.bottom() {
        buf.set_string(r.x, y, " ".repeat(r.width as usize), bg);
    }

    let horizontal = matches!(app.bar_pos, BarPos::Top | BarPos::Bottom);
    let label_w = |i: usize| swidth(items[i].label) + 2;
    let mut pages: Vec<Vec<usize>> = Vec::new();
    if horizontal {
        let avail = r.width.saturating_sub(10) as usize;
        let mut page = Vec::new();
        let mut used = 0;
        for i in 0..items.len() {
            let w = label_w(i) + 1;
            if used + w > avail && !page.is_empty() {
                pages.push(std::mem::take(&mut page));
                used = 0;
            }
            page.push(i);
            used += w;
        }
        pages.push(page);
    } else {
        let per = r.height.saturating_sub(2).max(1) as usize;
        let all: Vec<usize> = (0..items.len()).collect();
        pages = all.chunks(per).map(<[usize]>::to_vec).collect();
        if pages.is_empty() {
            pages.push(Vec::new());
        }
    }
    app.bar_page = app.bar_page.min(pages.len() - 1);
    let page_label = format!("{}/{}", app.bar_page + 1, pages.len());

    fn put(buf: &mut Buffer, hits: &mut Vec<(Rect, Hit)>, x: u16, y: u16, text: &str, st: Style, hit: Hit) -> u16 {
        let w = swidth(text) as u16;
        buf.set_string(x, y, text, st);
        hits.push((Rect::new(x, y, w, 1), hit));
        x + w
    }
    let style_for = |i: usize, shift: bool| match items[i].action {
        BarAction::ShiftLatch if shift => latched,
        _ if !items[i].enabled => off,
        _ => on,
    };

    let mut hits = Vec::new();
    if horizontal {
        let y = r.y;
        let mut x = put(buf, &mut hits, r.x, y, " < ", ctrl, Hit::PrevPage) + 1;
        for &i in &pages[app.bar_page] {
            let text = format!(" {} ", items[i].label);
            let hit = Hit::Action { action: items[i].action, enabled: items[i].enabled };
            x = put(buf, &mut hits, x, y, &text, style_for(i, app.shift), hit) + 1;
        }
        let right = r.right();
        let info = format!("{page_label} ");
        let info_x = right.saturating_sub(6 + swidth(&info) as u16);
        if info_x > x {
            buf.set_string(info_x, y, &info, bg);
        }
        put(buf, &mut hits, right - 6, y, " > ", ctrl, Hit::NextPage);
        put(buf, &mut hits, right - 3, y, " @ ", ctrl, Hit::CyclePos);
    } else {
        put(buf, &mut hits, r.x, r.y, " < ", ctrl, Hit::PrevPage);
        put(buf, &mut hits, r.x + 4, r.y, " @ ", ctrl, Hit::CyclePos);
        buf.set_string(r.x + 8, r.y, &page_label, bg);
        for (row, &i) in pages[app.bar_page].iter().enumerate() {
            let y = r.y + 1 + row as u16;
            let st = style_for(i, app.shift);
            let text = format!(" {:<w$}", items[i].label, w = (r.width as usize).saturating_sub(2));
            buf.set_stringn(r.x, y, &text, r.width as usize, st);
            hits.push((Rect::new(r.x, y, r.width, 1), Hit::Action { action: items[i].action, enabled: items[i].enabled }));
        }
        put(buf, &mut hits, r.x, r.bottom() - 1, " > ", ctrl, Hit::NextPage);
    }
    app.hits = hits;
}

fn draw_status(buf: &mut Buffer, r: Rect, app: &App) {
    let ed = &app.ed;
    let st = Style::default().add_modifier(Modifier::REVERSED);
    let l = ed.lang;
    let mode = match ed.ui_state() {
        UiState::Navigate => l.pick("NAVIGATE", "탐색"),
        UiState::Delete => l.pick("DELETE", "삭제"),
        UiState::Duplicate => l.pick("DUPLICATE", "복제"),
        UiState::WindowActive => l.pick("WINDOW:INPUT", "창:입력"),
        UiState::WindowWaiting => l.pick("WINDOW:WAITING", "창:대기"),
        UiState::WindowSearching => l.pick("WINDOW:SEARCH", "창:검색"),
        UiState::Prompt => l.pick("PROMPT", "입력창"),
        UiState::SnippetMenu => l.pick("SNIPPETS", "스니펫"),
    };
    let name = ed
        .path
        .as_deref()
        .map(|p| std::path::Path::new(p).file_name().map_or(p.to_owned(), |n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| l.pick("[scratch]", "[새 문서]").into());
    let mut left = format!(
        " {mode} │ {name}{} │ {}:{} │ {}",
        if ed.dirty { " [+]" } else { "" },
        ed.cursor.line + 1,
        ed.cursor.col + 1,
        if ed.wrap { "wrap" } else { "nowrap" },
    );
    if ed.mode == Mode::Duplicate {
        left.push_str(&format!(" │ {} {}", l.pick("markers", "마커"), ed.duplicate_targets().len()));
    }
    if let Some(h) = &app.highlighter {
        left.push_str(&format!(" │ {}", h.syntax.name));
    }
    if app.shift {
        left.push_str(" │ SHIFT");
    }
    let msg = ed.message.clone().unwrap_or_else(|| l.pick("Q: quit", "Q: 종료").into());
    let line = format!("{left} │ {msg}");
    buf.set_string(r.x, r.y, " ".repeat(r.width as usize), st);
    buf.set_stringn(r.x, r.y, &line, r.width as usize, st);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use witmed_core::{Document, Key, MemoryStorage};

    fn screen(app: &mut App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buf = term.backend().buffer().clone();
        // Skip the trailing cell of each double-width character.
        (0..h)
            .map(|y| {
                let mut row = String::new();
                let mut x = 0;
                while x < w {
                    let sym = buf[(x, y)].symbol();
                    row.push_str(sym);
                    x += (sym.width() as u16).max(1);
                }
                row
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn app(text: &str) -> App {
        App::new(Editor::new(Document::parse(text), Some("t.txt".into()), Box::new(MemoryStorage::default())))
    }

    #[test]
    fn renders_navigation_screen() {
        let mut a = app("hello 한글\nworld\n");
        let s = screen(&mut a, 60, 10);
        assert!(s.contains("hello"));
        assert!(s.contains("NAVIGATE"), "English is the default: {s}");
        assert!(s.contains(" w "));
    }

    #[test]
    fn renders_in_korean() {
        let mut a = app("hello\n");
        a.ed.lang = witmed_core::Lang::Ko;
        let s = screen(&mut a, 60, 10);
        assert!(s.contains("탐색"), "{s}");
        a.key(Key::Char('w'));
        let s = screen(&mut a, 60, 10);
        assert!(s.contains("창 · 입력"), "{s}");
    }

    #[test]
    fn renders_window_and_prompt_in_every_bar_position() {
        let mut a = app("one\ntwo\n");
        a.key(Key::Char('w'));
        for c in "abc".chars() {
            a.key(Key::Char(c));
        }
        for _ in 0..4 {
            let s = screen(&mut a, 60, 14);
            assert!(s.contains("window · input"), "{s}");
            assert!(s.contains("abc"));
            a.bar_pos = a.bar_pos.next();
        }
        a.key(Key::ForceNewline);
        a.key(Key::Char('.'));
        a.key(Key::Enter);
        a.key(Key::Char('b'));
        let s = screen(&mut a, 60, 14);
        assert!(s.contains("Characters to take"), "{s}");
    }

    fn frame(app: &mut App, w: u16, h: u16) -> Buffer {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        term.backend().buffer().clone()
    }

    fn app_at(path: &str, text: &str) -> App {
        App::new(Editor::new(Document::parse(text), Some(path.into()), Box::new(MemoryStorage::default())))
    }

    #[test]
    fn highlights_in_navigation_mode_only() {
        // Row 0 is the button bar; the document starts on row 1.
        let mut a = app_at("main.rs", "fn main() { let s = \"hi\"; } // done\n");
        let buf = frame(&mut a, 60, 8);
        assert_eq!(buf[(0, 1)].fg, Color::LightMagenta, "fn is a keyword");
        assert_eq!(buf[(20, 1)].fg, Color::LightGreen, "inside the string");
        assert_eq!(buf[(30, 1)].fg, Color::DarkGray, "inside the comment");
        assert!(screen(&mut a, 60, 8).contains("Rust"), "status shows the syntax");

        a.key(Key::Char('d')); // delete mode: plain text
        let buf = frame(&mut a, 60, 8);
        assert_eq!(buf[(0, 1)].fg, Color::Reset);
    }

    #[test]
    fn multiline_comment_and_unknown_files() {
        let mut a = app_at("x.c", "/* a\nint b\n*/ int c;\n");
        let buf = frame(&mut a, 60, 8);
        assert_eq!(buf[(0, 2)].fg, Color::DarkGray, "second line is still a comment");
        assert_eq!(buf[(3, 3)].fg, Color::LightCyan, "int after the comment is a type");

        let mut a = app_at("notes.txt", "fn x\n");
        let buf = frame(&mut a, 60, 8);
        assert_eq!(buf[(0, 1)].fg, Color::Reset);
        assert!(a.highlighter.is_none());
    }

    #[test]
    fn style_overrides_and_colors() {
        let syn = Syntax::from_xml(
            r##"<syntax name="S" extensions="s"><style class="keyword" color="#102030"/><keywords class="keyword">k</keywords></syntax>"##,
        )
        .unwrap();
        assert_eq!(class_styles(&syn)[0].fg, Some(Color::Rgb(0x10, 0x20, 0x30)));
        assert_eq!(parse_color("LightRed"), Some(Color::LightRed));
        assert_eq!(parse_color("pink"), None);
    }

    #[test]
    fn bar_click_with_shift_latch() {
        let mut a = app("x\n");
        a.key(Key::Char('w'));
        a.key(Key::Char('.'));
        a.key(Key::Enter);
        screen(&mut a, 80, 10);
        let shift = a.hits.iter().find(|(_, h)| matches!(h, Hit::Action { action: BarAction::ShiftLatch, .. })).unwrap().0;
        a.click(shift.x, shift.y);
        assert!(a.shift);
        // Bar "d" with shift latched opens the snippet menu (shift-d).
        let d = a.hits.iter().find(|(_, h)| matches!(h, Hit::Action { action: BarAction::Key(Key::Char('d')), .. })).unwrap().0;
        a.click(d.x, d.y);
        assert_eq!(a.ed.ui_state(), UiState::SnippetMenu);
        assert!(!a.shift);
    }
}
