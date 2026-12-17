use witmed_core::{Document, Editor, Key, Lang, MemoryStorage, Pos, UiState};

fn editor(text: &str) -> (Editor, MemoryStorage) {
    let storage = MemoryStorage::default();
    let ed = Editor::new(Document::parse(text), Some("dir/f.txt".into()), Box::new(storage.clone()));
    (ed, storage)
}

fn keys(ed: &mut Editor, s: &str) {
    for c in s.chars() {
        ed.handle(Key::Char(c));
    }
}

fn lines(ed: &Editor) -> Vec<&str> {
    ed.doc.lines().iter().map(String::as_str).collect()
}

/// Type a window line and send Enter.
fn line(ed: &mut Editor, s: &str) {
    keys(ed, s);
    ed.handle(Key::Enter);
}

#[test]
fn window_insert_at_cursor() {
    let (mut ed, _) = editor("hello\n");
    keys(&mut ed, "w");
    assert_eq!(ed.ui_state(), UiState::WindowActive);
    line(&mut ed, "ab");
    line(&mut ed, ".");
    assert_eq!(ed.ui_state(), UiState::WindowWaiting);
    keys(&mut ed, "i");
    assert_eq!(lines(&ed), ["abhello"]);
    assert_eq!(ed.ui_state(), UiState::Navigate);
}

#[test]
fn append_multiline_at_line_end() {
    let (mut ed, _) = editor("x\ny\n");
    keys(&mut ed, "w");
    line(&mut ed, "1");
    line(&mut ed, "2");
    line(&mut ed, ".");
    keys(&mut ed, "a");
    assert_eq!(lines(&ed), ["x1", "2", "y"]);
}

#[test]
fn take_line_then_discard_deletes_line_and_undo_restores() {
    let (mut ed, _) = editor("a\nb\nc\n");
    keys(&mut ed, "j");
    keys(&mut ed, "w");
    line(&mut ed, ".");
    keys(&mut ed, "r");
    assert_eq!(lines(&ed), ["a", "", "c"]);
    assert_eq!(ed.window.as_ref().unwrap().lines, ["b"]);
    keys(&mut ed, "d");
    assert_eq!(lines(&ed), ["a", "c"]);
    // The whole window session is one undo step.
    keys(&mut ed, "u");
    assert_eq!(lines(&ed), ["a", "b", "c"]);
    keys(&mut ed, "U");
    assert_eq!(lines(&ed), ["a", "c"]);
}

#[test]
fn undo_stack_has_no_branches() {
    let (mut ed, _) = editor("a\n");
    keys(&mut ed, "w");
    line(&mut ed, "1");
    line(&mut ed, ".");
    keys(&mut ed, "i");
    keys(&mut ed, "u");
    keys(&mut ed, "w");
    line(&mut ed, "2");
    line(&mut ed, ".");
    keys(&mut ed, "i");
    assert_eq!(lines(&ed), ["2a"]);
    keys(&mut ed, "U"); // redo stack was discarded
    assert_eq!(lines(&ed), ["2a"]);
}

#[test]
fn take_chars_appends_to_window_tail() {
    let (mut ed, _) = editor("abcdef\n");
    keys(&mut ed, "l");
    keys(&mut ed, "w");
    line(&mut ed, ".");
    keys(&mut ed, "b");
    assert_eq!(ed.ui_state(), UiState::Prompt);
    line(&mut ed, "3");
    assert_eq!(lines(&ed), ["aef"]);
    assert_eq!(ed.window.as_ref().unwrap().lines, ["bcd"]);
}

#[test]
fn escape_pattern_beats_completion() {
    // ".gitignore" starts with "." and would otherwise capture Enter.
    let (mut ed, _) = editor(".gitignore x\n");
    keys(&mut ed, "w");
    line(&mut ed, ".");
    assert_eq!(ed.ui_state(), UiState::WindowWaiting);
}

#[test]
fn completion_select_and_accept_with_backspace() {
    let (mut ed, _) = editor("foobar fooqux\n");
    keys(&mut ed, "w");
    keys(&mut ed, "fo");
    assert_eq!(ed.window.as_ref().unwrap().completion.items, ["foobar", "fooqux"]);
    ed.handle(Key::Enter); // select next → first item
    ed.handle(Key::Enter); // → second item
    ed.handle(Key::Tab); // previous → first item
    ed.handle(Key::Backspace); // accept
    assert_eq!(ed.window.as_ref().unwrap().lines, ["foobar"]);
    // Shift/mod-enter bypasses completion.
    keys(&mut ed, " fo");
    ed.handle(Key::ForceNewline);
    assert_eq!(ed.window.as_ref().unwrap().lines, ["foobar fo", ""]);
}

#[test]
fn delete_mode_marks_and_deletes() {
    let (mut ed, _) = editor("0\n1\n2\n3\n");
    keys(&mut ed, "dxjjx");
    ed.handle(Key::Enter);
    assert_eq!(lines(&ed), ["1", "3"]);
    assert_eq!(ed.ui_state(), UiState::Navigate);
}

#[test]
fn duplicate_range_take_chars_strips_prefix() {
    let (mut ed, _) = editor("# a\n# b\n# c\nd\n");
    keys(&mut ed, "msjjd");
    assert_eq!(ed.duplicate_targets().len(), 3);
    keys(&mut ed, "w");
    line(&mut ed, ".");
    keys(&mut ed, "b");
    line(&mut ed, "2");
    assert_eq!(lines(&ed), ["a", "b", "c", "d"]);
    // r/b in the duplicate path do not fill the window.
    assert_eq!(ed.window.as_ref().unwrap().lines, [""]);
    keys(&mut ed, "d");
    assert_eq!(ed.ui_state(), UiState::Duplicate);
}

#[test]
fn duplicate_line_commands_dedupe_per_line() {
    let (mut ed, _) = editor("xy\n");
    keys(&mut ed, "m"); // duplicate mode
    keys(&mut ed, "s"); // range marker at (0,0)
    keys(&mut ed, "l");
    keys(&mut ed, "r"); // cursor marker at (0,1), same line
    keys(&mut ed, "w");
    keys(&mut ed, "!");
    ed.handle(Key::ForceNewline);
    line(&mut ed, ".");
    keys(&mut ed, "a");
    assert_eq!(lines(&ed), ["xy!"]);
    // i applies at each distinct position.
    keys(&mut ed, "w");
    keys(&mut ed, "_");
    ed.handle(Key::ForceNewline);
    line(&mut ed, ".");
    keys(&mut ed, "i");
    assert_eq!(lines(&ed), ["_x_y!"]);
}

#[test]
fn duplicate_marker_toggle_and_no_marker_guard() {
    let (mut ed, _) = editor("a\n");
    keys(&mut ed, "mrr");
    assert!(ed.duplicate_targets().is_empty());
    keys(&mut ed, "w");
    assert_eq!(ed.ui_state(), UiState::Duplicate);
    assert!(ed.message.is_some());
    keys(&mut ed, "q");
    assert_eq!(ed.ui_state(), UiState::Navigate);
}

#[test]
fn chained_search() {
    let (mut ed, _) = editor("a b c a b d\n");
    keys(&mut ed, "w");
    keys(&mut ed, "a b");
    ed.handle(Key::ForceNewline);
    line(&mut ed, ".");
    keys(&mut ed, "f");
    assert_eq!(ed.ui_state(), UiState::WindowSearching);
    assert_eq!(ed.cursor, Pos::new(0, 6));
    keys(&mut ed, "f");
    assert_eq!(ed.cursor, Pos::new(0, 8));
    assert_eq!(ed.search_highlight, Some((Pos::new(0, 6), Pos::new(0, 9))));
    keys(&mut ed, "f"); // no further "a", no wrap-around
    assert_eq!(ed.cursor, Pos::new(0, 8));
    keys(&mut ed, "F");
    assert_eq!(ed.ui_state(), UiState::WindowWaiting);
}

#[test]
fn repeat_last_navigation() {
    let (mut ed, _) = editor("0\n1\n2\n3\n4\n5\n");
    keys(&mut ed, "j");
    keys(&mut ed, "r");
    line(&mut ed, "3");
    assert_eq!(ed.cursor.line, 4);
}

/// Make an edit so the buffer is dirty.
fn dirty(ed: &mut Editor) {
    keys(ed, "w");
    line(ed, "x");
    line(ed, ".");
    keys(ed, "i");
    assert!(ed.dirty);
}

#[test]
fn quit_needs_confirmation_when_dirty() {
    let (mut ed, _) = editor("a\n");
    keys(&mut ed, "Q");
    assert!(ed.quit, "clean buffer quits at once");

    let (mut ed, _) = editor("a\n");
    dirty(&mut ed);
    keys(&mut ed, "Q");
    assert!(!ed.quit);
    assert!(ed.message.is_some());
    keys(&mut ed, "j"); // any other key disarms
    keys(&mut ed, "Q");
    assert!(!ed.quit);
    keys(&mut ed, "Q");
    assert!(ed.quit);
}

#[test]
fn new_scratch_buffer_resets_session() {
    let (mut ed, _) = editor("a\nb\n");
    dirty(&mut ed);
    keys(&mut ed, "NN");
    assert_eq!(lines(&ed), [""]);
    assert_eq!(ed.path, None);
    assert!(!ed.dirty);
    keys(&mut ed, "u"); // history belongs to the old buffer
    assert_eq!(lines(&ed), [""]);
}

#[test]
fn open_file_by_path() {
    let (mut ed, storage) = editor("a\n");
    storage.0.borrow_mut().files.insert("dir/other.txt".into(), "one\r\ntwo\r\n".into());
    keys(&mut ed, "O");
    assert_eq!(ed.prompt.as_ref().unwrap().input, format!("dir{}", std::path::MAIN_SEPARATOR));
    ed.prompt.as_mut().unwrap().input.clear();
    line(&mut ed, "dir/other.txt");
    assert_eq!(lines(&ed), ["one", "two"]);
    assert_eq!(ed.path.as_deref(), Some("dir/other.txt"));

    keys(&mut ed, "O");
    ed.prompt.as_mut().unwrap().input.clear();
    line(&mut ed, "missing.txt");
    assert!(ed.message.as_deref().unwrap().contains("Could not open"));
    assert_eq!(lines(&ed), ["one", "two"]);
}

#[test]
fn messages_follow_language() {
    let (mut ed, _) = editor("a\n");
    assert_eq!(ed.lang, Lang::En);
    keys(&mut ed, "u");
    assert_eq!(ed.message.as_deref(), Some("Nothing to undo"));
    ed.lang = Lang::Ko;
    keys(&mut ed, "u");
    assert_eq!(ed.message.as_deref(), Some("되돌릴 작업이 없습니다"));
    keys(&mut ed, "r");
    assert_eq!(ed.prompt.as_ref().unwrap().label, "반복 횟수");
}

#[test]
fn file_commands_from_waiting_window() {
    let (mut ed, _) = editor("a\n");
    keys(&mut ed, "w");
    line(&mut ed, ".");
    keys(&mut ed, "q"); // plain q is not bound in the waiting state
    assert_eq!(ed.ui_state(), UiState::WindowWaiting);
    keys(&mut ed, "N");
    assert_eq!(ed.ui_state(), UiState::Navigate);
    assert!(ed.window.is_none());
    keys(&mut ed, "w");
    line(&mut ed, ".");
    keys(&mut ed, "Q");
    assert!(ed.quit);
}

#[test]
fn snippets_and_save() {
    let (mut ed, storage) = editor("text\n");
    keys(&mut ed, "w");
    line(&mut ed, "snip");
    line(&mut ed, ".");
    keys(&mut ed, "s");
    line(&mut ed, "greet");
    assert_eq!(storage.0.borrow().snippets["greet"], "snip");
    keys(&mut ed, "p");
    line(&mut ed, "greet");
    assert_eq!(ed.window.as_ref().unwrap().lines, ["snip", "snip"]);
    keys(&mut ed, "i");
    keys(&mut ed, "w");
    line(&mut ed, ".");
    keys(&mut ed, "S");
    assert_eq!(ed.prompt.as_ref().unwrap().input, "f.txt");
    ed.handle(Key::Enter);
    assert_eq!(storage.0.borrow().files["dir/f.txt"], "snip\nsniptext\n");
    assert!(!ed.dirty);
}
