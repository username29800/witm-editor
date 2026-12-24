//! Drawing: button bar, text area with the inline window, status line and
//! pop-ups.

use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use witmed_core::syntax::{StyleDef, Syntax};
use witmed_core::text::glen;
use witmed_core::{Phase, Pos, Window};

use crate::app::{Action, App, BarPos};

const SIDE_BAR_WIDTH: u16 = 26;
const BAR_BG: Color = Color::Indexed(236);
const WIN_BG: Color = Color::Indexed(235);
const WIN_STATUS_BG: Color = Color::Blue;

/// Display width of a grapheme. Tabs take four cells; zero-width
/// graphemes (control characters) are drawn as one `·`.
pub fn gw(g: &str) -> usize {
    if g == "\t" {
        4
    } else {
        UnicodeWidthStr::width(g).max(1)
    }
}

fn shown(g: &str) -> &str {
    if g == "\t" {
        "    "
    } else if UnicodeWidthStr::width(g) == 0 {
        "·"
    } else {
        g
    }
}

/// Cells taken by the first `col` graphemes of `s`.
pub fn width_to(s: &str, col: usize) -> usize {
    s.graphemes(true).take(col).map(gw).sum()
}

fn str_width(s: &str) -> usize {
    s.graphemes(true).map(gw).sum()
}

/// Grapheme ranges of `s` that fit in `width` cells each.
pub fn wrap_segments(s: &str, width: usize) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    let (mut start, mut w, mut i) = (0, 0, 0);
    for g in s.graphemes(true) {
        let gwid = gw(g);
        if w + gwid > width && i > start {
            v.push((start, i));
            start = i;
            w = 0;
        }
        w += gwid;
        i += 1;
    }
    v.push((start, i));
    v
}

/// Writes `s` at (x, y), clipped to `max` cells. Returns cells written.
fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, max: usize, style: Style) -> usize {
    let mut used = 0;
    for g in s.graphemes(true) {
        let w = gw(g);
        if used + w > max {
            break;
        }
        buf.set_stringn(x + used as u16, y, shown(g), w, style);
        used += w;
    }
    used
}

fn fill(buf: &mut Buffer, r: Rect, style: Style) {
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            buf[(x, y)].set_symbol(" ").set_style(style);
        }
    }
}

fn color(name: &str) -> Option<Color> {
    let n = name.to_ascii_lowercase();
    if let Some(hex) = n.strip_prefix('#') {
        let v = u32::from_str_radix(hex, 16).ok()?;
        return Some(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
    }
    Some(match n.as_str() {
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

/// Default look of the rule classes; a `<style>` in the rule file overrides it.
pub fn class_style(syn: &Syntax, class: &str) -> Style {
    if let Some(StyleDef { color: c, bold, italic, underline, .. }) = syn.style_for(class) {
        let mut s = Style::default();
        if let Some(c) = c.as_deref().and_then(color) {
            s = s.fg(c);
        }
        if *bold {
            s = s.add_modifier(Modifier::BOLD);
        }
        if *italic {
            s = s.add_modifier(Modifier::ITALIC);
        }
        if *underline {
            s = s.add_modifier(Modifier::UNDERLINED);
        }
        return s;
    }
    let s = Style::default();
    match class {
        "comment" => s.fg(Color::Indexed(245)),
        "string" | "code" => s.fg(Color::Green),
        "keyword" => s.fg(Color::Magenta),
        "type" => s.fg(Color::Cyan),
        "number" | "constant" => s.fg(Color::Yellow),
        "preproc" => s.fg(Color::LightBlue),
        "function" | "builtin" => s.fg(Color::Blue),
        "tag" => s.fg(Color::LightBlue),
        "attribute" | "variable" => s.fg(Color::LightCyan),
        "heading" => s.fg(Color::LightYellow).add_modifier(Modifier::BOLD),
        "emphasis" => s.add_modifier(Modifier::ITALIC),
        "link" => s.fg(Color::LightBlue).add_modifier(Modifier::UNDERLINED),
        _ => s,
    }
}

pub fn draw(f: &mut Frame, app: &mut App) {
    app.hits.clear();
    let area = f.area();
    if area.width < 8 || area.height < 4 {
        return;
    }
    let status = Rect { y: area.bottom() - 1, height: 1, ..area };
    let main = Rect { height: area.height - 1, ..area };
    let side = SIDE_BAR_WIDTH.min(main.width / 2);
    let (bar, text) = match app.bar_pos {
        BarPos::Top => (Rect { height: 1, ..main }, Rect { y: main.y + 1, height: main.height - 1, ..main }),
        BarPos::Bottom => (Rect { y: main.bottom() - 1, height: 1, ..main }, Rect { height: main.height - 1, ..main }),
        BarPos::Left => (Rect { width: side, ..main }, Rect { x: main.x + side, width: main.width - side, ..main }),
        BarPos::Right => (Rect { x: main.right() - side, width: side, ..main }, Rect { width: main.width - side, ..main }),
    };
    draw_bar(f.buffer_mut(), app, bar);
    let out = draw_text(f.buffer_mut(), app, text);
    let mut cursor = out.doc_cursor;
    if out.win_cursor.is_some() {
        cursor = out.win_cursor;
    }

    // Prompt: in the window's status row when the window is shown,
    // otherwise on the editor status line.
    let prompt = prompt_text(app);
    match (&prompt, out.win_status) {
        (Some((s, cx)), Some(r)) => {
            let buf = f.buffer_mut();
            let st = Style::default().bg(WIN_STATUS_BG).fg(Color::White);
            fill(buf, r, st);
            put(buf, r.x, r.y, s, r.width as usize, st);
            cursor = Some((r.x + (*cx).min(r.width as usize - 1) as u16, r.y));
            draw_status(f.buffer_mut(), app, status, None);
        }
        (Some((s, cx)), None) => {
            let buf = f.buffer_mut();
            let st = Style::default().bg(Color::Indexed(238)).fg(Color::White);
            fill(buf, status, st);
            put(buf, status.x, status.y, s, status.width as usize, st);
            cursor = Some((status.x + (*cx).min(status.width as usize - 1) as u16, status.y));
        }
        (None, _) => draw_status(f.buffer_mut(), app, status, out.win_status),
    }

    if let (Some(c), Some((x, y))) = (app.ed.window.as_ref().and_then(|w| w.completion.as_ref()), out.win_cursor) {
        draw_completion(f, text, x, y, &c.items, c.index);
    }
    if let Some(m) = &app.ed.menu {
        draw_menu(f, app, area, m.index);
        cursor = None;
    }
    if let Some((x, y)) = cursor {
        f.set_cursor_position((x, y));
    }
}

/// The prompt (or snippet picker) line and the cursor's cell offset in it.
fn prompt_text(app: &App) -> Option<(String, usize)> {
    let ed = &app.ed;
    if ed.picker.is_some() {
        let p = ed.picker.as_ref()?;
        let names = ed.picker_names();
        let label = ed.lang.pick("Snippet", "스니펫");
        let filt = ed.lang.pick("filter", "필터");
        let s = match names.get(p.index) {
            Some(n) => format!("{label}: {n} ({}/{})  [{filt}: {}]", p.index + 1, names.len(), p.filter),
            None => format!("{label}: -  [{filt}: {}]", p.filter),
        };
        let w = str_width(&s);
        return Some((s, w.saturating_sub(1)));
    }
    let p = ed.prompt.as_ref()?;
    let head = format!("{}: ", p.label);
    let cx = str_width(&head) + width_to(&p.input, p.cur);
    let mut line = head + &p.input;
    if !p.hint.is_empty() {
        line.push_str("   ");
        line.push_str(&p.hint);
    }
    Some((line, cx))
}

fn bar_style() -> Style {
    Style::default().bg(BAR_BG).fg(Color::White)
}

fn button_style() -> Style {
    Style::default().bg(Color::Indexed(240)).fg(Color::White).add_modifier(Modifier::BOLD)
}

fn draw_bar(buf: &mut Buffer, app: &mut App, r: Rect) {
    fill(buf, r, bar_style());
    let items = app.ed.bar_items();
    let item_text = |i: &witmed_core::BarItem| (i.key.clone(), format!(":{} ", i.desc));
    let key_style = |enabled: bool| {
        let s = bar_style().add_modifier(Modifier::BOLD);
        if enabled {
            s.fg(Color::Yellow)
        } else {
            s.fg(Color::Gray)
        }
    };
    let pos_label = "⇄F6";
    if matches!(app.bar_pos, BarPos::Top | BarPos::Bottom) {
        let left = [(format!(" {pos_label} "), Action::BarMove), (" ◀F7 ".to_string(), Action::BarPrev)];
        let right_w = str_width(" 99/99 F8▶ ") + str_width(&format!(" {pos_label} "));
        let left_w: usize = left.iter().map(|(s, _)| str_width(s)).sum();
        let inner = (r.width as usize).saturating_sub(left_w + right_w + 2).max(1);
        // Pack items into pages.
        let mut pages: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0;
        for (i, it) in items.iter().enumerate() {
            let (k, d) = item_text(it);
            let w = 1 + str_width(&k) + str_width(&d);
            if used + w > inner && !pages.last().expect("one page").is_empty() {
                pages.push(Vec::new());
                used = 0;
            }
            pages.last_mut().expect("one page").push(i);
            used += w;
        }
        app.bar_pages = pages.len();
        app.bar_page = app.bar_page.min(pages.len() - 1);
        let mut x = r.x;
        for (s, a) in left {
            let w = put(buf, x, r.y, &s, (r.right() - x) as usize, button_style());
            app.hits.push((Rect::new(x, r.y, w as u16, 1), a));
            x += w as u16 + 1;
        }
        let limit = r.x as usize + left_w + 2 + inner;
        for &i in &pages[app.bar_page] {
            let it = &items[i];
            let (k, d) = item_text(it);
            let start = x;
            let room = limit.saturating_sub(x as usize);
            let w1 = put(buf, x + 1, r.y, &k, room.saturating_sub(1), key_style(it.send.is_some()));
            x += 1 + w1 as u16;
            let w2 = put(buf, x, r.y, &d, limit.saturating_sub(x as usize), bar_style());
            x += w2 as u16;
            if let Some(k) = it.send {
                app.hits.push((Rect::new(start, r.y, x - start, 1), Action::Key(k)));
            }
        }
        let next = format!(" {}/{} F8▶ ", app.bar_page + 1, app.bar_pages);
        let pos = format!(" {pos_label} ");
        let mut x = r.right().saturating_sub((str_width(&next) + 1 + str_width(&pos)) as u16);
        let w = put(buf, x, r.y, &next, str_width(&next), button_style());
        app.hits.push((Rect::new(x, r.y, w as u16, 1), Action::BarNext));
        x += w as u16 + 1;
        let w = put(buf, x, r.y, &pos, str_width(&pos), button_style());
        app.hits.push((Rect::new(x, r.y, w as u16, 1), Action::BarMove));
    } else {
        let width = r.width as usize;
        let rows = (r.height as usize).saturating_sub(4).max(1);
        app.bar_pages = items.len().div_ceil(rows).max(1);
        app.bar_page = app.bar_page.min(app.bar_pages - 1);
        let mut line = |y: u16, s: &str, a: Action| {
            fill(buf, Rect::new(r.x, y, r.width, 1), button_style());
            put(buf, r.x, y, s, width, button_style());
            app.hits.push((Rect::new(r.x, y, r.width, 1), a));
        };
        line(r.y, &format!(" {pos_label}"), Action::BarMove);
        line(r.y + 1, " ▲F7", Action::BarPrev);
        line(r.bottom() - 2, &format!(" ▼F8 {}/{}", app.bar_page + 1, app.bar_pages), Action::BarNext);
        line(r.bottom() - 1, &format!(" {pos_label}"), Action::BarMove);
        for (n, it) in items.iter().skip(app.bar_page * rows).take(rows).enumerate() {
            let y = r.y + 2 + n as u16;
            let (k, d) = item_text(it);
            let w1 = put(buf, r.x + 1, y, &k, width.saturating_sub(1), key_style(it.send.is_some()));
            let x = r.x + 1 + w1 as u16;
            put(buf, x, y, &d, width.saturating_sub(1 + w1), bar_style());
            if let Some(k) = it.send {
                app.hits.push((Rect::new(r.x, y, r.width, 1), Action::Key(k)));
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VRow {
    /// Document line, grapheme range, first segment of the line.
    Line(usize, usize, usize, bool),
    /// Window row; the last one is its status row.
    Win(usize),
}

#[derive(Default)]
struct TextOut {
    doc_cursor: Option<(u16, u16)>,
    win_cursor: Option<(u16, u16)>,
    win_status: Option<Rect>,
}

/// A window's content as display rows: (line, first grapheme, end). With
/// wrapping on, long lines are split to `width`; when the cursor sits at the
/// end of a line that exactly fills the last row, an empty row follows so
/// the cursor has a cell.
fn window_rows(w: &Window, wrap: bool, width: usize) -> Vec<(usize, usize, usize)> {
    let mut v = Vec::new();
    for (li, line) in w.lines.iter().enumerate() {
        if !wrap {
            v.push((li, 0, glen(line)));
            continue;
        }
        let segs = wrap_segments(line, width);
        let (a, b) = *segs.last().expect("at least one segment");
        v.extend(segs.into_iter().map(|(a, b)| (li, a, b)));
        if li == w.cur.line && w.cur.col == b && b > a && width_to(line, b) - width_to(line, a) >= width {
            v.push((li, b, b));
        }
    }
    v
}

fn draw_text(buf: &mut Buffer, app: &mut App, area: Rect) -> TextOut {
    let mut out = TextOut::default();
    // With wrapping on, the window grows to fit its wrapped rows; like
    // newlines, wrapped rows never make it shrink again.
    if app.ed.wrap {
        let gutter = app.ed.doc().lines().len().to_string().len().max(3) + 2;
        let tw = (area.width as usize).saturating_sub(gutter).max(1);
        if let Some(w) = app.ed.window.as_mut() {
            w.rows = w.rows.max(window_rows(w, true, tw).len());
        }
    }
    let ed = &app.ed;
    let lines = ed.doc().lines();
    let n = lines.len();
    let gutter = n.to_string().len().max(3) + 2;
    if (area.width as usize) <= gutter + 4 || area.height < 3 {
        return out;
    }
    let tw = area.width as usize - gutter;
    let th = area.height as usize;
    let wrap = ed.wrap;
    let win = ed.window.as_ref().filter(|w| w.phase != Phase::Searching);
    let focus = win.map(|w| w.anchor.line).unwrap_or(ed.cursor.line).min(n - 1);

    // Horizontal scroll follows the cursor when lines are not wrapped.
    if wrap {
        app.hscroll = 0;
    } else {
        let cx = width_to(&lines[ed.cursor.line], ed.cursor.col);
        if cx < app.hscroll {
            app.hscroll = cx;
        } else if cx >= app.hscroll + tw {
            app.hscroll = cx + 1 - tw;
        }
    }
    let hs = app.hscroll;
    let segs = |l: usize| -> Vec<(usize, usize)> {
        if wrap {
            wrap_segments(&lines[l], tw)
        } else {
            vec![(0, glen(&lines[l]))]
        }
    };
    let rows_between = |a: usize, b: usize| -> usize { (a..=b).map(|l| segs(l).len()).sum() };

    // Window size: content rows (capped to the screen) plus the status row.
    let h = win.map(|w| w.rows.min(th.saturating_sub(2).max(1)) + 1).unwrap_or(0);

    if app.top > focus {
        app.top = focus;
    }
    while app.top < focus && rows_between(app.top, focus) > th {
        app.top += 1;
    }
    let mut above = false;
    if h > 0 {
        let end = rows_between(app.top, focus);
        let start = end - segs(focus).len();
        if end + h > th {
            if start >= h {
                above = true;
            } else {
                while app.top < focus && rows_between(app.top, focus) + h > th {
                    app.top += 1;
                }
            }
        }
    }

    let mut rows: Vec<VRow> = Vec::new();
    let win_rows = (0..h).map(VRow::Win);
    for l in app.top..n {
        if l == focus && above {
            rows.extend(win_rows.clone());
        }
        for (i, (a, b)) in segs(l).into_iter().enumerate() {
            rows.push(VRow::Line(l, a, b, i == 0));
        }
        if l == focus && h > 0 && !above {
            rows.extend(win_rows.clone());
        }
        if rows.len() >= th + h && l >= focus {
            break;
        }
    }
    if above {
        rows.drain(..h);
    }
    rows.truncate(th);

    // The window spans the whole line area; the anchor line only decides
    // whether it opens below (top-left corner at the anchor) or above.
    let (wx, ww) = if win.is_some() { (0, tw) } else { (0, 0) };
    let wx_abs = area.x + (gutter + wx) as u16;

    let syn = app.syntax.and_then(|i| app.syntaxes.get(i));
    let mut class_cache: HashMap<usize, Style> = HashMap::new();
    let markers = if ed.mode == witmed_core::Mode::Duplicate { ed.markers() } else { Vec::new() };
    let hits = ed.search_hits();
    let mut spans_line: Option<(usize, Vec<witmed_core::syntax::Span>)> = None;

    for (y, row) in rows.iter().enumerate() {
        let y = area.y + y as u16;
        match *row {
            VRow::Line(l, a, b, first) => {
                let line = &lines[l];
                // Gutter: mark column and line number.
                let gstyle = Style::default().fg(Color::Indexed(242));
                if first {
                    let (mark, ms) = if ed.delete_marks.contains(&l) {
                        ("x", Style::default().fg(Color::LightRed).add_modifier(Modifier::BOLD))
                    } else if markers.iter().any(|m| m.line == l) {
                        ("▸", Style::default().fg(Color::LightGreen))
                    } else {
                        (" ", gstyle)
                    };
                    put(buf, area.x, y, mark, 1, ms);
                    let num = format!("{:>w$} ", l + 1, w = gutter - 2);
                    put(buf, area.x + 1, y, &num, gutter - 1, gstyle);
                }
                if ed.delete_marks.contains(&l) {
                    fill(buf, Rect::new(area.x + gutter as u16, y, tw as u16, 1), Style::default().bg(Color::Indexed(52)));
                }
                if let Some(id) = app.syntax {
                    if spans_line.as_ref().map(|(sl, _)| *sl) != Some(l) {
                        let sp = app.hl.line(&app.syntaxes, id, ed.version(), lines, l);
                        spans_line = Some((l, sp));
                    }
                }
                let spans: &[witmed_core::syntax::Span] = match &spans_line {
                    Some((sl, sp)) if *sl == l && syn.is_some() => sp,
                    _ => &[],
                };
                let mut cx = 0usize; // cells from segment start (before scroll)
                let base_x = area.x + gutter as u16;
                for (col, (byte, g)) in line.grapheme_indices(true).enumerate().skip(a).take(b - a) {
                    let w = gw(g);
                    let mut st = if ed.delete_marks.contains(&l) { Style::default().bg(Color::Indexed(52)) } else { Style::default() };
                    if let Some(s) = spans.iter().find(|s| s.start <= byte && byte < s.end) {
                        let syn = syn.expect("spans imply a syntax");
                        let cs = *class_cache.entry(s.class).or_insert_with(|| class_style(syn, syn.class_name(s.class)));
                        st = st.patch(cs);
                    }
                    let p = Pos::new(l, col);
                    if hits.iter().any(|(s, e)| *s <= p && p < *e) {
                        st = st.bg(Color::Yellow).fg(Color::Black);
                    }
                    if markers.contains(&p) {
                        st = st.bg(Color::Green).fg(Color::Black);
                    }
                    if cx >= hs && cx - hs + w <= tw {
                        put(buf, base_x + (cx - hs) as u16, y, g, w, st);
                    }
                    cx += w;
                }
                if a == b && markers.contains(&Pos::new(l, a)) && hs == 0 {
                    put(buf, base_x, y, " ", 1, Style::default().bg(Color::Green));
                }
                let c = ed.cursor;
                let last_seg = b == glen(line);
                if c.line == l && c.col >= a && (c.col < b || last_seg) {
                    let x = width_to(line, c.col) - width_to(line, a);
                    if x >= hs && x - hs < tw {
                        out.doc_cursor = Some((base_x + (x - hs) as u16, y));
                    }
                }
            }
            VRow::Win(i) => {
                let w = win.expect("window rows imply a window");
                let r = Rect::new(wx_abs, y, ww as u16, 1);
                if i + 1 == h {
                    let st = Style::default().bg(WIN_STATUS_BG).fg(Color::White);
                    fill(buf, r, st);
                    put(buf, r.x, y, &format!(" {}", ed.window_status()), ww, st);
                    out.win_status = Some(r);
                    continue;
                }
                let st = Style::default().bg(WIN_BG).fg(Color::White);
                fill(buf, r, st);
                let content = h - 1;
                let vis = window_rows(w, wrap, ww);
                // Display row of the cursor: the last row of its line that
                // starts at or before it.
                let crow = vis.iter().rposition(|&(l, a, _)| l == w.cur.line && a <= w.cur.col).unwrap_or(0);
                let wtop = if crow >= content { crow + 1 - content } else { 0 };
                let vi = wtop + i;
                let Some(&(li, a, b)) = vis.get(vi) else { continue };
                let text = &w.lines[li];
                let cur_line = &w.lines[w.cur.line];
                let cur_x = width_to(cur_line, w.cur.col) - width_to(cur_line, vis[crow].1);
                let whs = if wrap || cur_x + 1 < ww { 0 } else { cur_x + 2 - ww };
                let mut cx = 0usize;
                for g in text.graphemes(true).skip(a).take(b - a) {
                    let gwid = gw(g);
                    if cx >= whs && cx - whs + gwid <= ww {
                        put(buf, r.x + (cx - whs) as u16, y, g, gwid, st);
                    }
                    cx += gwid;
                }
                if w.phase == Phase::Active && vi == crow {
                    out.win_cursor = Some((r.x + (cur_x - whs) as u16, y));
                }
            }
        }
    }
    out
}

fn draw_status(buf: &mut Buffer, app: &App, r: Rect, _win_status: Option<Rect>) {
    let ed = &app.ed;
    let st = Style::default().bg(Color::Indexed(238)).fg(Color::White);
    fill(buf, r, st);
    let name = ed.path().map(str::to_string).unwrap_or_else(|| ed.lang.pick("[scratch]", "[스크래치]").to_string());
    let dirty = if ed.is_dirty() { " [+]" } else { "" };
    let left = format!(" {} │ {name}{dirty}", ed.mode_label());
    let mut right = String::new();
    if let Some(s) = app.syntax_name() {
        right.push_str(s);
        right.push_str("  ");
    }
    if ed.wrap {
        right.push_str(ed.lang.pick("wrap  ", "줄바꿈  "));
    }
    right.push_str(&format!("{}:{} ", ed.cursor.line + 1, ed.cursor.col + 1));
    let width = r.width as usize;
    let used = put(buf, r.x, r.y, &left, width, st.add_modifier(Modifier::BOLD));
    let rw = str_width(&right);
    if let Some(m) = &ed.message {
        let room = width.saturating_sub(used + rw + 3);
        put(buf, r.x + used as u16 + 2, r.y, m, room, st.fg(Color::LightYellow));
    }
    if used + rw < width {
        put(buf, r.right() - rw as u16, r.y, &right, rw, st);
    }
}

fn draw_completion(f: &mut Frame, area: Rect, x: u16, y: u16, items: &[String], index: usize) {
    const MAX: usize = 8;
    let shown_n = items.len().min(MAX);
    let first = if index >= MAX { index + 1 - MAX } else { 0 };
    let w = items.iter().map(|s| str_width(s)).max().unwrap_or(1).min(area.width as usize - 2) + 2;
    let h = shown_n as u16;
    let below = y + 1 + h <= area.bottom();
    let top = if below { y + 1 } else { y.saturating_sub(h).max(area.y) };
    let left = x.min(area.right().saturating_sub(w as u16));
    let r = Rect::new(left, top, w as u16, h);
    f.render_widget(Clear, r);
    let buf = f.buffer_mut();
    for (n, item) in items.iter().enumerate().skip(first).take(shown_n) {
        let st = if n == index {
            Style::default().bg(Color::LightYellow).fg(Color::Black)
        } else {
            Style::default().bg(Color::Indexed(239)).fg(Color::White)
        };
        let yy = top + (n - first) as u16;
        fill(buf, Rect::new(left, yy, w as u16, 1), st);
        put(buf, left + 1, yy, item, w - 2, st);
    }
}

fn draw_menu(f: &mut Frame, app: &App, area: Rect, index: usize) {
    let ed = &app.ed;
    let w = (area.width * 3 / 4).max(20).min(area.width);
    let h = (area.height * 3 / 4).max(6).min(area.height);
    let r = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    f.render_widget(Clear, r);
    let title = ed.lang.pick(" Snippets — x/d delete, q/esc close ", " 스니펫 — x/d 삭제, q/esc 닫기 ");
    let block = Block::default().borders(Borders::ALL).title(title);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let names: Vec<&String> = ed.snippets().keys().collect();
    let list_h = (inner.height as usize / 2).max(1);
    let first = if index >= list_h { index + 1 - list_h } else { 0 };
    let mut out: Vec<Line> = Vec::new();
    for (i, n) in names.iter().enumerate().skip(first).take(list_h) {
        let st = if i == index { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() };
        out.push(Line::styled(format!(" {n}"), st));
    }
    while out.len() < list_h {
        out.push(Line::raw(""));
    }
    out.push(Line::styled("─".repeat(inner.width as usize), Style::default().fg(Color::Indexed(242))));
    if let Some(name) = names.get(index) {
        for l in ed.snippets()[*name].lines() {
            out.push(Line::raw(l.replace('\t', "    ")));
        }
    }
    f.render_widget(Paragraph::new(out), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use witmed_core::syntax::SyntaxSet;
    use witmed_core::{Editor, Key, Lang, MemoryStorage};

    fn app(text: &str, path: &str) -> App {
        let mut st = MemoryStorage::default();
        st.files.insert(path.into(), text.into());
        let mut ed = Editor::new(Box::new(st), Lang::En);
        ed.open(path);
        let mut a = App::new(ed, SyntaxSet::builtin());
        a.refresh_syntax();
        a
    }

    fn screen(a: &mut App, w: u16, h: u16) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, a)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..h)
            .map(|y| {
                let mut s = String::new();
                let mut skip = 0;
                for x in 0..w {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    let sym = buf[(x, y)].symbol();
                    skip = UnicodeWidthStr::width(sym).saturating_sub(1);
                    s.push_str(sym);
                }
                s
            })
            .collect()
    }

    #[test]
    fn wrap_segments_respect_width() {
        assert_eq!(wrap_segments("abcdef", 4), vec![(0, 4), (4, 6)]);
        assert_eq!(wrap_segments("한글한글", 5), vec![(0, 2), (2, 4)]);
        assert_eq!(wrap_segments("", 5), vec![(0, 0)]);
    }

    #[test]
    fn window_is_inline_below_the_anchor_and_pushes_lines_down() {
        let mut a = app("one\ntwo\nthree\n", "t.txt");
        a.act(Action::Key(Key::Char('j')));
        a.act(Action::Key(Key::Char('w')));
        let s = screen(&mut a, 60, 12);
        // row 0 is the bar; rows 1.. are text.
        assert!(s[2].contains("two"), "{s:#?}");
        assert!(s[4].contains("lines 1"), "{s:#?}"); // window: 1 content row + status row
        assert!(s[5].contains("three"), "{s:#?}");
        assert!(s[0].contains("i") || s[0].contains("F2"), "{s:#?}");
    }

    #[test]
    fn window_flips_to_other_corners_near_the_edges() {
        let text: String = (0..20).map(|i| format!("a{i}\n")).collect();
        let mut a = app(&text, "t.txt");
        for _ in 0..7 {
            a.act(Action::Key(Key::Char('j')));
        }
        a.act(Action::Key(Key::Char('w')));
        // 10 rows: bar, 8 text rows, status. Line a7 is on the last text row,
        // so the window opens above it and the lines above move up.
        let s = screen(&mut a, 40, 10);
        assert!(s[8].contains("a7"), "{s:#?}");
        assert!(s[7].contains("lines 1"), "{s:#?}");
        assert!(s[1].contains("a2"), "{s:#?}");

    }

    #[test]
    fn window_spans_the_line_area_wherever_the_cursor_is() {
        let mut a = app(&format!("{}\n", "x".repeat(35)), "t.txt");
        a.act(Action::Key(Key::Char('-')));
        a.act(Action::Key(Key::Char('w')));
        for c in "hi".chars() {
            a.act(Action::Key(Key::Char(c)));
        }
        // gutter 5 + text 35 = 40 columns: the window starts right after the
        // gutter and runs to the right edge, not from the cursor.
        let s = screen(&mut a, 40, 8);
        assert_eq!(&s[2][..7], "     hi", "{s:#?}");
        assert!(s[3][5..].contains("lines"), "{s:#?}");
        let mut t = Terminal::new(TestBackend::new(40, 8)).unwrap();
        t.draw(|f| draw(f, &mut a)).unwrap();
        let buf = t.backend().buffer().clone();
        let bg = buf[(5, 3)].bg;
        assert!((5..40).all(|x| buf[(x, 3)].bg == bg), "status row spans the width");
    }

    #[test]
    fn window_lines_wrap_when_wrapping_is_on() {
        let mut a = app("x\n", "t.txt");
        a.act(Action::Key(Key::Char('e'))); // wrap on
        a.act(Action::Key(Key::Char('w')));
        // 40 columns: gutter 5, so window rows hold 35 cells.
        let text = format!("{}{}", "a".repeat(35), "b".repeat(10));
        for c in text.chars() {
            a.act(Action::Key(Key::Char(c)));
        }
        let s = screen(&mut a, 40, 10);
        assert_eq!(&s[2][5..], "a".repeat(35), "{s:#?}");
        assert!(s[3][5..].starts_with(&"b".repeat(10)), "{s:#?}");
        assert!(s[4].contains("lines 1"), "{s:#?}");
        assert_eq!(a.ed.window.as_ref().unwrap().rows, 2);
        // Wrapped rows never shrink the window again.
        for _ in 0..10 {
            a.act(Action::Key(Key::Backspace));
        }
        let s = screen(&mut a, 40, 10);
        assert!(s[4].contains("lines 1"), "{s:#?}");
        assert_eq!(a.ed.window.as_ref().unwrap().rows, 2);
        // The line now exactly fills its row, so the cursor at its end gets
        // an empty row of its own.
        let w = a.ed.window.as_ref().unwrap();
        assert_eq!(window_rows(w, true, 35), [(0, 0, 35), (0, 35, 35)]);
        assert!(s[3][5..].trim().is_empty(), "{s:#?}");

        // With wrapping off the line scrolls sideways instead.
        let mut a = app("x\n", "t.txt");
        a.act(Action::Key(Key::Char('w')));
        for c in text.chars() {
            a.act(Action::Key(Key::Char(c)));
        }
        let s = screen(&mut a, 40, 10);
        assert!(s[2].ends_with('b') || s[2].trim_end().ends_with('b'), "{s:#?}");
        assert!(s[3].contains("lines 1"), "{s:#?}");
    }

    #[test]
    fn bar_shows_navigation_keys_and_moves() {
        let mut a = app("x\n", "t.txt");
        let s = screen(&mut a, 120, 8);
        assert!(s[0].contains("w:window"), "{}", s[0]);
        assert!(s[0].contains("◀F7") && s[0].contains("F8▶"), "{}", s[0]);
        a.act(Action::BarMove);
        let s = screen(&mut a, 120, 8);
        assert!(s[6].contains("w:window"), "{s:#?}");
    }

    #[test]
    fn syntax_is_detected_and_named() {
        let mut a = app("fn main() {}\n", "m.rs");
        let s = screen(&mut a, 80, 6);
        assert!(s[5].contains("Rust"), "{}", s[5]);
    }
}
