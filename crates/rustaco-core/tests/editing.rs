use rustaco_core::{
    units, units_to_string, Edit, EditError, Editor, Eol, Movement, Position, Range, Selection,
    TextModel,
};

fn p(line: usize, column: usize) -> Position {
    Position::new(line, column)
}

fn caret(line: usize, column: usize) -> Selection {
    Selection::caret(p(line, column))
}

#[test]
fn model_reads_lines_and_value() {
    let m = TextModel::new("alpha\nbeta\n\ngamma");
    assert_eq!(m.line_count(), 4);
    assert_eq!(m.line_content(3), Some(String::new()));
    assert_eq!(m.line_content(5), None);
    assert_eq!(m.value(), "alpha\nbeta\n\ngamma");
    assert_eq!(m.eol(), Eol::Lf);
}

#[test]
fn crlf_is_detected_and_preserved_in_value() {
    let m = TextModel::new("one\r\ntwo\r\n");
    assert_eq!(m.eol(), Eol::CrLf);
    assert_eq!(m.line_count(), 3);
    assert_eq!(m.value(), "one\r\ntwo\r\n");
    assert_eq!(m.offset_at(p(2, 1)), 5);
}

#[test]
fn columns_count_utf16_code_units() {
    // '😀' is one code point but two UTF-16 units.
    let m = TextModel::new("a😀b");
    assert_eq!(m.line_max_column(1), Some(5));
    assert_eq!(m.position_right(p(1, 2)), p(1, 4));
    assert_eq!(m.position_left(p(1, 4)), p(1, 2));
    assert_eq!(m.offset_at(p(1, 4)), 3);
    assert_eq!(m.position_at(3), p(1, 4));
}

#[test]
fn positions_are_validated() {
    let m = TextModel::new("ab\ncd");
    assert_eq!(m.validate_position(p(0, 0)), p(1, 1));
    assert_eq!(m.validate_position(p(9, 9)), p(2, 3));
    assert_eq!(m.validate_position(p(1, 99)), p(1, 3));
}

#[test]
fn offsets_round_trip() {
    let m = TextModel::new("héllo\nwörld\n😀!");
    for offset in 0..m.offset_at(m.end_position()) {
        let pos = m.position_at(offset);
        assert_eq!(m.offset_at(pos), offset, "offset {offset} -> {pos:?}");
    }
}

#[test]
fn value_in_range_spans_lines() {
    let m = TextModel::new("abc\ndef\nghi");
    assert_eq!(m.value_in_range(Range::new(p(1, 2), p(3, 2))), "bc\ndef\ng");
    assert_eq!(m.value_in_range(Range::new(p(2, 1), p(2, 3))), "de");
}

#[test]
fn single_insert_and_multi_line_insert() {
    let mut e = Editor::new("hello world");
    e.execute_edits(
        &[Edit {
            range: Range::new(p(1, 6), p(1, 6)),
            text: units(","),
            auto_whitespace: false,
            force_move_markers: false,
        }],
        None,
        false,
    )
    .unwrap();
    assert_eq!(e.value(), "hello, world");

    e.execute_edits(
        &[Edit {
            range: Range::new(p(1, 7), p(1, 7)),
            text: units("\nbig\n"),
            auto_whitespace: false,
            force_move_markers: false,
        }],
        None,
        false,
    )
    .unwrap();
    assert_eq!(e.value(), "hello,\nbig\n world");
    assert_eq!(e.model().line_count(), 3);
}

#[test]
fn typing_moves_caret_past_inserted_text() {
    let mut e = Editor::new("ab");
    e.set_selections(&[caret(1, 2)]);
    e.type_text("XYZ").unwrap();
    assert_eq!(e.value(), "aXYZb");
    assert_eq!(e.primary_selection(), caret(1, 5));
}

#[test]
fn typing_over_a_selection_replaces_it() {
    let mut e = Editor::new("hello world");
    e.set_selections(&[Selection {
        anchor: p(1, 1),
        active: p(1, 6),
    }]);
    e.type_text("bye").unwrap();
    assert_eq!(e.value(), "bye world");
    assert_eq!(e.primary_selection(), caret(1, 4));
}

#[test]
fn multi_cursor_typing_keeps_every_caret() {
    let mut e = Editor::new("a\nb\nc");
    e.set_selections(&[caret(1, 2), caret(2, 2), caret(3, 2)]);
    e.type_text("!").unwrap();
    assert_eq!(e.value(), "a!\nb!\nc!");
    assert_eq!(e.selections(), &[caret(1, 3), caret(2, 3), caret(3, 3)]);
}

#[test]
fn multi_cursor_newline_shifts_later_carets_down() {
    let mut e = Editor::new("one\ntwo");
    e.set_selections(&[caret(1, 4), caret(2, 4)]);
    e.type_text("\n").unwrap();
    assert_eq!(e.value(), "one\n\ntwo\n");
    assert_eq!(e.selections(), &[caret(2, 1), caret(4, 1)]);
}

#[test]
fn delete_left_joins_lines_at_column_one() {
    let mut e = Editor::new("ab\ncd");
    e.set_selections(&[caret(2, 1)]);
    e.delete_left().unwrap();
    assert_eq!(e.value(), "abcd");
    assert_eq!(e.primary_selection(), caret(1, 3));
}

#[test]
fn delete_right_removes_following_char() {
    let mut e = Editor::new("a😀b");
    e.set_selections(&[caret(1, 2)]);
    e.delete_right().unwrap();
    assert_eq!(e.value(), "ab");
}

#[test]
fn overlapping_edits_are_rejected() {
    let mut m = TextModel::new("abcdef");
    let err = m
        .apply_edits(
            &[
                Edit {
                    range: Range::new(p(1, 1), p(1, 4)),
                    text: units("x"),
                    auto_whitespace: false,
                    force_move_markers: false,
                },
                Edit {
                    range: Range::new(p(1, 3), p(1, 5)),
                    text: units("y"),
                    auto_whitespace: false,
                    force_move_markers: false,
                },
            ],
            false,
            &[],
        )
        .unwrap_err();
    assert!(matches!(err, EditError::Overlapping { .. }));
    assert_eq!(
        m.value(),
        "abcdef",
        "failed batch must not change the model"
    );
}

#[test]
fn undo_and_redo_restore_text_and_selections() {
    let mut e = Editor::new("base");
    e.set_selections(&[caret(1, 5)]);
    e.type_text("!").unwrap();
    e.push_undo_stop();
    e.type_text("?").unwrap();
    assert_eq!(e.value(), "base!?");

    e.undo().unwrap();
    assert_eq!(e.value(), "base!");
    e.undo().unwrap();
    assert_eq!(e.value(), "base");
    assert_eq!(e.primary_selection(), caret(1, 5));

    e.redo().unwrap();
    assert_eq!(e.value(), "base!");
    e.redo().unwrap();
    assert_eq!(e.value(), "base!?");
    assert!(e.redo().is_none());
}

#[test]
fn typing_words_coalesces_into_one_undo_step() {
    let mut e = Editor::new("");
    for ch in "hello".chars() {
        e.type_text(&ch.to_string()).unwrap();
    }
    assert_eq!(e.value(), "hello");
    e.undo().unwrap();
    assert_eq!(e.value(), "");
    assert!(e.undo().is_none());
}

#[test]
fn new_edit_clears_redo_history() {
    let mut e = Editor::new("x");
    e.set_selections(&[caret(1, 2)]);
    e.type_text("y").unwrap();
    e.push_undo_stop();
    e.undo().unwrap();
    e.type_text("z").unwrap();
    assert!(e.redo().is_none());
    assert_eq!(e.value(), "xz");
}

#[test]
fn undo_restores_multi_line_deletion() {
    let mut e = Editor::new("one\ntwo\nthree");
    e.set_selections(&[Selection {
        anchor: p(1, 2),
        active: p(3, 3),
    }]);
    e.type_text("").unwrap();
    assert_eq!(e.value(), "oree");
    e.undo().unwrap();
    assert_eq!(e.value(), "one\ntwo\nthree");
}

#[test]
fn set_value_clears_history() {
    let mut e = Editor::new("a");
    e.set_selections(&[caret(1, 2)]);
    e.type_text("b").unwrap();
    e.set_value("fresh");
    assert!(!e.model().can_undo());
    assert_eq!(e.primary_selection(), caret(1, 1));
}

#[test]
fn read_only_blocks_edits_but_not_reads() {
    let mut e = Editor::new("locked");
    e.set_read_only(true);
    assert_eq!(e.type_text("x").unwrap_err(), EditError::ReadOnly);
    assert_eq!(e.delete_left().unwrap_err(), EditError::ReadOnly);
    assert_eq!(e.value(), "locked");
    e.move_cursor(Movement::Bottom, false);
    assert_eq!(e.primary_selection(), caret(1, 7));
}

#[test]
fn cursor_movement_crosses_lines_and_extends_selection() {
    let mut e = Editor::new("abc\nde");
    e.set_selections(&[caret(1, 4)]);
    e.move_cursor(Movement::Right, false);
    assert_eq!(e.primary_selection(), caret(2, 1));
    e.move_cursor(Movement::Right, true);
    assert_eq!(
        e.primary_selection(),
        Selection {
            anchor: p(2, 1),
            active: p(2, 2)
        }
    );
    // Up without select leaves a selection from its start, as Monaco's moveUp does.
    e.move_cursor(Movement::Up, false);
    assert_eq!(e.primary_selection(), caret(1, 1));
    e.move_cursor(Movement::Down, false);
    assert_eq!(e.primary_selection(), caret(2, 1));
    e.move_cursor(Movement::Up, false);
    e.move_cursor(Movement::LineEnd, false);
    assert_eq!(e.primary_selection(), caret(1, 4));
    e.move_cursor(Movement::Bottom, true);
    assert_eq!(e.primary_selection().active, p(2, 3));
}

#[test]
fn select_all_then_type_replaces_document() {
    let mut e = Editor::new("one\ntwo");
    e.select_all();
    e.type_text("x").unwrap();
    assert_eq!(e.value(), "x");
}

#[test]
fn duplicate_carets_collapse() {
    let mut e = Editor::new("abc");
    e.set_selections(&[caret(1, 2), caret(1, 2)]);
    assert_eq!(e.selections().len(), 1);
}

#[test]
fn change_events_describe_offsets_and_lengths() {
    let mut e = Editor::new("ab\ncd");
    let changes = e
        .execute_edits(
            &[Edit {
                range: Range::new(p(1, 2), p(2, 2)),
                text: units("-"),
                auto_whitespace: false,
                force_move_markers: false,
            }],
            None,
            false,
        )
        .unwrap();
    assert_eq!(changes.len(), 1);
    let c = &changes[0];
    assert_eq!(c.range_offset, 1);
    assert_eq!(c.range_length, 3);
    assert_eq!(units_to_string(&c.text), "-");
    assert_eq!(e.value(), "a-d");
}

#[test]
fn redo_of_a_lone_surrogate_gives_replacement_char_as_monaco_does() {
    // Monaco stores undo entries as UTF-16 and reads them back with a TextDecoder, so a redo applies
    // U+FFFD where the edit inserted a lone low surrogate. The first insert still keeps the unit.
    let mut m = TextModel::new("ab");
    let edit = Edit {
        range: Range::new(p(1, 2), p(1, 2)),
        text: vec![0xDC00],
        auto_whitespace: false,
        force_move_markers: false,
    };
    m.apply_edits(&[edit], false, &[caret(1, 2)]).unwrap();
    assert_eq!(m.value_units(), vec![b'a' as u16, 0xDC00, b'b' as u16]);
    m.push_stack_element();
    m.undo().unwrap();
    assert_eq!(m.value_units(), vec![b'a' as u16, b'b' as u16]);
    m.redo().unwrap();
    assert_eq!(m.value_units(), vec![b'a' as u16, 0xFFFD, b'b' as u16]);
}

#[test]
fn history_that_does_not_fit_the_text_is_dropped() {
    let mut model = TextModel::new("abcd");
    let at = |start, end| Range::new(p(1, start), p(1, end));
    let edits = [Edit::new(at(1, 2), "x"), Edit::new(at(2, 3), "y")];
    model.apply_edits(&edits, true, &[]).unwrap();
    // Each of the two letters is now half of a character, so both undone ranges would grow over it.
    let all = [Edit::new(at(1, 5), "\u{1F600}")];
    model.apply_edits_without_history(&all).unwrap();
    assert!(model.undo().is_none());
    assert_eq!(model.value(), "\u{1F600}");
    assert!(!model.can_undo() && !model.can_redo());
}
