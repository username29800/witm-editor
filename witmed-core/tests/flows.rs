use witmed_core::{Editor, Key, Lang, MemoryStorage, Mode, Phase, Pos, PromptKind};

fn editor(text: &str) -> Editor {
    let mut st = MemoryStorage::default();
    st.files.insert("t.txt".into(), text.into());
    let mut ed = Editor::new(Box::new(st), Lang::En);
    ed.open("t.txt");
    ed
}

/// Sends characters; `\n` becomes Enter.
fn typ(ed: &mut Editor, s: &str) {
    for c in s.chars() {
        ed.handle(if c == '\n' { Key::Enter } else { Key::Char(c) });
    }
}

fn lines(ed: &Editor) -> Vec<String> {
    ed.doc().lines().to_vec()
}

fn phase(ed: &Editor) -> Option<Phase> {
    ed.window.as_ref().map(|w| w.phase)
}

#[test]
fn insert_at_cursor_is_one_undo_step() {
    let mut ed = editor("hello\n");
    typ(&mut ed, "lw");
    typ(&mut ed, "XY\n.\n");
    assert_eq!(phase(&ed), Some(Phase::Waiting));
    assert_eq!(ed.window.as_ref().unwrap().lines, ["XY"]);
    typ(&mut ed, "i");
    assert!(ed.window.is_none());
    assert_eq!(ed.mode, Mode::Navigate);
    assert_eq!(lines(&ed), ["hXYello"]);
    typ(&mut ed, "u");
    assert_eq!(lines(&ed), ["hello"]);
    typ(&mut ed, "U");
    assert_eq!(lines(&ed), ["hXYello"]);
}

#[test]
fn escape_on_first_line_leaves_empty_window_and_append() {
    let mut ed = editor("ab\ncd\n");
    typ(&mut ed, "w.\n");
    assert!(ed.window.as_ref().unwrap().is_empty());
    typ(&mut ed, "e");
    assert_eq!(phase(&ed), Some(Phase::Active));
    typ(&mut ed, "!!\n.\na");
    assert_eq!(lines(&ed), ["ab!!", "cd"]);
}

#[test]
fn window_rows_grow_and_never_shrink() {
    let mut ed = editor("\n");
    typ(&mut ed, "w1\n2\n3");
    assert_eq!(ed.window.as_ref().unwrap().rows, 3);
    for _ in 0..4 {
        ed.handle(Key::Backspace);
    }
    let w = ed.window.as_ref().unwrap();
    assert_eq!(w.lines, ["1"]);
    assert_eq!(w.rows, 3);
}

#[test]
fn completion_list_keys() {
    let mut ed = editor("alphabet alpine\n");
    typ(&mut ed, "wal\n");
    let items = ed.window.as_ref().unwrap().completion.as_ref().unwrap().items.clone();
    assert_eq!(items, ["alphabet", "alpine"]);
    typ(&mut ed, "fefkpl");
    assert_eq!(ed.window.as_ref().unwrap().lines, ["alpine"]);
    // Enter inside the list leaves it and inserts a newline.
    typ(&mut ed, " al\n");
    assert!(ed.window.as_ref().unwrap().completion.is_some());
    ed.handle(Key::Enter);
    assert_eq!(ed.window.as_ref().unwrap().lines, ["alpine al", ""]);
    // Backspace leaves the list without editing.
    typ(&mut ed, "alp\n");
    ed.handle(Key::Backspace);
    assert!(ed.window.as_ref().unwrap().completion.is_none());
    assert_eq!(ed.window.as_ref().unwrap().lines[1], "alp");
    // Mod-Enter skips completion.
    ed.handle(Key::ForceNewline);
    assert_eq!(ed.window.as_ref().unwrap().lines.len(), 3);
}

#[test]
fn window_emacs_navigation() {
    let mut ed = editor("\n");
    typ(&mut ed, "wabc");
    ed.handle(Key::ForceNewline);
    typ(&mut ed, "de");
    ed.handle(Key::Ctrl('p'));
    ed.handle(Key::Ctrl('a'));
    ed.handle(Key::Ctrl('f'));
    typ(&mut ed, "X");
    ed.handle(Key::Ctrl('n'));
    ed.handle(Key::Ctrl('e'));
    ed.handle(Key::Ctrl('b'));
    typ(&mut ed, "Y");
    assert_eq!(ed.window.as_ref().unwrap().lines, ["aXbc", "dYe"]);
}

#[test]
fn delete_mode_marks_and_deletes() {
    let mut ed = editor("a\nb\nc\nd\n");
    typ(&mut ed, "dxjjxkd");
    assert_eq!(ed.delete_marks.iter().copied().collect::<Vec<_>>(), [0, 1, 2]);
    typ(&mut ed, "x"); // unmark line 1
    ed.handle(Key::Enter);
    assert_eq!(ed.mode, Mode::Navigate);
    assert_eq!(lines(&ed), ["b", "d"]);
    typ(&mut ed, "u");
    assert_eq!(lines(&ed), ["a", "b", "c", "d"]);
}

#[test]
fn duplicate_range_insert_and_return() {
    let mut ed = editor("a\nb\nc\nd\n");
    typ(&mut ed, "msjjd");
    assert_eq!(ed.markers(), [Pos::new(0, 0), Pos::new(1, 0), Pos::new(2, 0)]);
    typ(&mut ed, "kkd"); // range changes, markers follow
    assert_eq!(ed.markers(), [Pos::new(0, 0)]);
    typ(&mut ed, "jjjdw> ");
    ed.handle(Key::Esc);
    typ(&mut ed, "i");
    assert_eq!(lines(&ed), ["> a", "> b", "> c", "> d"]);
    assert_eq!(ed.mode, Mode::Duplicate);
    typ(&mut ed, "q");
    assert_eq!(ed.mode, Mode::Navigate);
    typ(&mut ed, "u");
    assert_eq!(lines(&ed), ["a", "b", "c", "d"]);
}

#[test]
fn duplicate_cursor_markers_and_no_marker_guard() {
    let mut ed = editor("abc\nabc\n");
    typ(&mut ed, "mw");
    assert!(ed.window.is_none());
    assert!(ed.message.is_some());
    typ(&mut ed, "lrjrkr"); // toggle (0,1) off again
    assert_eq!(ed.markers(), [Pos::new(1, 1)]);
    typ(&mut ed, "kr");
    typ(&mut ed, "w-");
    ed.handle(Key::Esc);
    typ(&mut ed, "i");
    assert_eq!(lines(&ed), ["a-bc", "a-bc"]);
}

#[test]
fn duplicate_take_lines_one_per_marker() {
    let mut ed = editor("abcd\nefgh\nij\n");
    typ(&mut ed, "msjdw");
    ed.handle(Key::Esc);
    // r takes the line of every marker, in line order, one window line each.
    typ(&mut ed, "r");
    assert_eq!(lines(&ed), ["", "", "ij"]);
    assert_eq!(ed.window.as_ref().unwrap().lines, ["abcd", "efgh"]);
    // Edit each line, then insert: line i goes back to marker i.
    typ(&mut ed, "e");
    ed.handle(Key::Ctrl('p'));
    ed.handle(Key::Ctrl('a'));
    typ(&mut ed, "1:");
    ed.handle(Key::Ctrl('n'));
    ed.handle(Key::Ctrl('a'));
    typ(&mut ed, "2:");
    ed.handle(Key::Esc);
    typ(&mut ed, "i");
    assert_eq!(lines(&ed), ["1:abcd", "2:efgh", "ij"]);
    assert_eq!(ed.mode, Mode::Duplicate);
    // The whole session is one undo step.
    typ(&mut ed, "qu");
    assert_eq!(lines(&ed), ["abcd", "efgh", "ij"]);
}

#[test]
fn duplicate_take_chars_one_per_marker() {
    let mut ed = editor("abcd\nefgh\nij\n");
    typ(&mut ed, "msjjdw");
    ed.handle(Key::Esc);
    typ(&mut ed, "b2\n");
    assert_eq!(lines(&ed), ["cd", "gh", ""]);
    assert_eq!(ed.window.as_ref().unwrap().lines, ["ab", "ef", "ij"]);
    // Append: each marker line gets its own run back at its end.
    typ(&mut ed, "a");
    assert_eq!(lines(&ed), ["cdab", "ghef", "ij"]);
}

#[test]
fn duplicate_take_then_changed_line_count_uses_whole_text() {
    let mut ed = editor("ab\ncd\n");
    typ(&mut ed, "msjdw");
    ed.handle(Key::Esc);
    typ(&mut ed, "r");
    typ(&mut ed, "e");
    ed.handle(Key::ForceNewline);
    typ(&mut ed, "x");
    ed.handle(Key::Esc);
    typ(&mut ed, "i");
    // Three window lines for two markers: every marker gets all of it.
    assert_eq!(lines(&ed), ["ab", "cd", "x", "ab", "cd", "x"]);
}

#[test]
fn duplicate_take_then_discard_deletes_lines() {
    let mut ed = editor("abcd\nefgh\nij\n");
    typ(&mut ed, "msjdw");
    ed.handle(Key::Esc);
    typ(&mut ed, "r");
    typ(&mut ed, "d"); // discarding on emptied lines deletes them
    assert_eq!(lines(&ed), ["ij"]);
    assert_eq!(ed.mode, Mode::Duplicate);
}

#[test]
fn take_line_then_discard_deletes_line() {
    let mut ed = editor("x\ny\n");
    typ(&mut ed, "w.\nr");
    assert_eq!(lines(&ed), ["", "y"]);
    assert_eq!(ed.window.as_ref().unwrap().lines, ["x"]);
    typ(&mut ed, "d");
    assert_eq!(lines(&ed), ["y"]);
    typ(&mut ed, "u");
    assert_eq!(lines(&ed), ["x", "y"]);
}

#[test]
fn take_chars_then_append() {
    let mut ed = editor("abcdef\n");
    typ(&mut ed, "lw.\nb3\n");
    assert_eq!(lines(&ed), ["aef"]);
    assert_eq!(ed.window.as_ref().unwrap().lines, ["bcd"]);
    typ(&mut ed, "a");
    assert_eq!(lines(&ed), ["aefbcd"]);
}

#[test]
fn chain_search() {
    let mut ed = editor("foo bar\nx foo baz foo bar\n");
    typ(&mut ed, "wfoo bar");
    ed.handle(Key::Esc);
    typ(&mut ed, "f");
    assert_eq!(phase(&ed), Some(Phase::Searching));
    assert_eq!(ed.cursor, Pos::new(1, 2));
    typ(&mut ed, "f"); // "baz" != "bar": look for "foo" again
    assert_eq!(ed.cursor, Pos::new(1, 10));
    typ(&mut ed, "f"); // next word "bar" matches: chain extends
    assert_eq!(ed.cursor, Pos::new(1, 14));
    assert_eq!(ed.search_hits().len(), 2);
    typ(&mut ed, "f"); // nothing further, no wrap
    assert_eq!(ed.cursor, Pos::new(1, 14));
    assert!(ed.message.is_some());
    typ(&mut ed, "0F");
    assert_eq!(phase(&ed), Some(Phase::Waiting));
    assert_eq!(ed.window.as_ref().unwrap().anchor, Pos::new(1, 0));
}

#[test]
fn snippets_save_load_append_delete() {
    let mut ed = editor("\n");
    typ(&mut ed, "whi");
    ed.handle(Key::Esc);
    typ(&mut ed, "sgreet\n");
    assert_eq!(ed.snippets().get("greet").map(String::as_str), Some("hi"));
    typ(&mut ed, "p\n");
    assert_eq!(ed.window.as_ref().unwrap().lines, ["hihi"]);
    typ(&mut ed, "e");
    typ(&mut ed, "x");
    ed.handle(Key::Esc);
    typ(&mut ed, "l\n");
    assert_eq!(ed.window.as_ref().unwrap().lines, ["hi"]);
    typ(&mut ed, "Dx");
    assert!(ed.snippets().is_empty());
    assert!(ed.menu.is_none());
}

#[test]
fn save_same_name_and_new_path() {
    let mut ed = editor("a\n");
    typ(&mut ed, "wz");
    ed.handle(Key::Esc);
    typ(&mut ed, "i");
    typ(&mut ed, "w.\nS");
    assert_eq!(ed.prompt.as_ref().unwrap().input, "t.txt");
    ed.handle(Key::Enter);
    assert!(!ed.is_dirty());
    typ(&mut ed, "S");
    for _ in 0..5 {
        ed.handle(Key::Backspace);
    }
    typ(&mut ed, "u.txt\n");
    assert_eq!(ed.prompt.as_ref().unwrap().kind, PromptKind::SaveDir("u.txt".into()));
    for _ in 0..ed.prompt.as_ref().unwrap().input.len() {
        ed.handle(Key::Backspace);
    }
    typ(&mut ed, "out\n");
    assert!(ed.path().unwrap().ends_with("u.txt"));
    assert!(ed.path().unwrap().starts_with("out"));
}

#[test]
fn quit_guard_and_shift_toggle() {
    let mut ed = editor("a\n");
    typ(&mut ed, "wb");
    ed.handle(Key::Esc);
    ed.handle(Key::ShiftToggle);
    assert!(ed.shift_latched());
    typ(&mut ed, "s"); // becomes S
    assert!(matches!(ed.prompt.as_ref().unwrap().kind, PromptKind::SaveName));
    ed.handle(Key::Esc);
    typ(&mut ed, "q");
    assert!(!ed.quit);
    typ(&mut ed, "q");
    assert!(ed.quit);
}

#[test]
fn repeat_wrap_and_file_commands() {
    let mut ed = editor("1\n2\n3\n4\n5\n");
    typ(&mut ed, "j");
    typ(&mut ed, "r3\n");
    assert_eq!(ed.cursor.line, 4);
    typ(&mut ed, "e");
    assert!(ed.wrap);
    typ(&mut ed, "N");
    assert_eq!(lines(&ed), [""]);
    assert_eq!(ed.path(), None);
    typ(&mut ed, "Ot.txt\n");
    assert_eq!(lines(&ed).len(), 5);
    typ(&mut ed, "Q");
    assert!(ed.quit);
}

#[test]
fn bar_lists_waiting_keys() {
    let mut ed = editor("\n");
    typ(&mut ed, "w");
    ed.handle(Key::Esc);
    let keys: Vec<String> = ed.bar_items().into_iter().map(|b| b.key).collect();
    for k in ["i", "a", "f", "r", "b", "d", "s", "p", "e", "c", "l", "q", "n", "o", "D", "S", "shift"] {
        assert!(keys.iter().any(|x| x == k), "{k} missing from {keys:?}");
    }
}

#[test]
fn open_prompt_completes_paths_with_tab() {
    let mut st = MemoryStorage::default();
    for f in ["src/main.rs", "src/lib.rs", "Readme.md", "res/a.txt", "res2/b.txt", ".hidden"] {
        st.files.insert(f.into(), "x\n".into());
    }
    let mut ed = Editor::new(Box::new(st), Lang::En);
    let input = |ed: &Editor| ed.prompt.as_ref().unwrap().input.clone();
    let hint = |ed: &Editor| ed.prompt.as_ref().unwrap().hint.clone();
    typ(&mut ed, "O");
    assert_eq!(ed.prompt.as_ref().unwrap().kind, PromptKind::OpenPath);
    // Several matches complete to their common prefix and are listed.
    typ(&mut ed, "r");
    ed.handle(Key::Tab);
    assert_eq!(input(&ed), "res");
    assert_eq!(hint(&ed), "res/  res2/");
    // Typing clears the hint; a unique match completes, a directory gets '/'.
    typ(&mut ed, "/");
    assert_eq!(hint(&ed), "");
    ed.handle(Key::Tab);
    assert_eq!(input(&ed), "res/a.txt");
    // Case is ignored only when nothing matches exactly.
    for _ in 0..9 {
        ed.handle(Key::Backspace);
    }
    typ(&mut ed, "rea");
    ed.handle(Key::Tab);
    assert_eq!(input(&ed), "Readme.md");
    for _ in 0..9 {
        ed.handle(Key::Backspace);
    }
    // Several matches with no longer common prefix only list them.
    for _ in 0..9 {
        ed.handle(Key::Backspace);
    }
    typ(&mut ed, "src/");
    ed.handle(Key::Tab);
    assert_eq!(input(&ed), "src/");
    assert_eq!(hint(&ed), "lib.rs  main.rs");
    typ(&mut ed, "m");
    ed.handle(Key::Tab);
    assert_eq!(input(&ed), "src/main.rs");
    // Hidden entries need a leading dot; no match says so.
    ed.handle(Key::Ctrl('a'));
    for _ in 0..11 {
        ed.handle(Key::Delete);
    }
    typ(&mut ed, ".");
    ed.handle(Key::Tab);
    assert_eq!(input(&ed), ".hidden");
    typ(&mut ed, "z");
    ed.handle(Key::Tab);
    assert_eq!(hint(&ed), "(no match)");
    // Completion only touches the text before the cursor.
    for _ in 0..8 {
        ed.handle(Key::Backspace);
    }
    typ(&mut ed, "src/l");
    typ(&mut ed, "X");
    ed.handle(Key::Left);
    ed.handle(Key::Tab);
    assert_eq!(input(&ed), "src/lib.rsX");
    ed.handle(Key::Delete);
    typ(&mut ed, "\n");
    assert_eq!(ed.path(), Some("src/lib.rs"));
}
