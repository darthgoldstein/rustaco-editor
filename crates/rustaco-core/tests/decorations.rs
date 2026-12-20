use rustaco_core::{
    DecorationOptions, Edit, NewDecoration, Position, Range, Stickiness, TextModel,
};

fn r(sl: usize, sc: usize, el: usize, ec: usize) -> Range {
    Range::new(Position::new(sl, sc), Position::new(el, ec))
}

fn dec(range: Range) -> NewDecoration {
    NewDecoration {
        range,
        options: DecorationOptions::default(),
    }
}

#[test]
fn added_decoration_reports_its_range() {
    let mut m = TextModel::new("hello world");
    let ids = m.delta_decorations(1, &[], &[dec(r(1, 7, 1, 10))]);
    assert_eq!(ids.len(), 1);
    assert_eq!(m.decoration_range(ids[0]), Some(r(1, 7, 1, 10)));
    assert_eq!(m.decoration_range(999), None);
}

#[test]
fn decoration_moves_with_an_edit_before_it() {
    let mut m = TextModel::new("hello world");
    let id = m.delta_decorations(1, &[], &[dec(r(1, 7, 1, 10))])[0];
    m.apply_edits(&[Edit::new(r(1, 1, 1, 1), "XX")], false, &[])
        .unwrap();
    assert_eq!(m.value(), "XXhello world");
    assert_eq!(m.decoration_range(id), Some(r(1, 9, 1, 12)));
}

#[test]
fn decoration_grows_with_an_edit_inside_it() {
    let mut m = TextModel::new("hello world");
    let id = m.delta_decorations(1, &[], &[dec(r(1, 7, 1, 10))])[0];
    m.apply_edits(&[Edit::new(r(1, 8, 1, 8), "ZZ")], false, &[])
        .unwrap();
    assert_eq!(m.decoration_range(id), Some(r(1, 7, 1, 12)));
}

#[test]
fn delta_reuses_the_id_at_the_same_index() {
    let mut m = TextModel::new("abcdef");
    let ids = m.delta_decorations(1, &[], &[dec(r(1, 1, 1, 2)), dec(r(1, 3, 1, 4))]);
    assert_eq!(ids.len(), 2);
    let again = m.delta_decorations(1, &[ids[0]], &[dec(r(1, 5, 1, 6))]);
    assert_eq!(again, vec![ids[0]]);
    assert_eq!(m.decoration_range(ids[0]), Some(r(1, 5, 1, 6)));
    assert_eq!(m.decoration_range(ids[1]), Some(r(1, 3, 1, 4)));
}

#[test]
fn delta_removes_surplus_old_ids_and_adds_surplus_new_ones() {
    let mut m = TextModel::new("abcdef");
    let ids = m.delta_decorations(1, &[], &[dec(r(1, 1, 1, 2))]);
    let out = m.delta_decorations(1, &ids, &[dec(r(1, 2, 1, 3)), dec(r(1, 4, 1, 5))]);
    assert_eq!(out[0], ids[0]);
    assert_ne!(out[1], ids[0]);
    assert_eq!(m.decoration_range(out[1]), Some(r(1, 4, 1, 5)));
    let out = m.delta_decorations(1, &out, &[]);
    assert!(out.is_empty());
    assert_eq!(m.decoration_range(ids[0]), None);
}

#[test]
fn change_range_and_options() {
    let mut m = TextModel::new("abcdef");
    let id = m.delta_decorations(1, &[], &[dec(r(1, 1, 1, 2))])[0];
    m.change_decoration_range(id, r(1, 3, 1, 5));
    assert_eq!(m.decoration_range(id), Some(r(1, 3, 1, 5)));
    let options = DecorationOptions {
        stickiness: Stickiness::GrowsOnlyWhenTypingAfter,
        glyph_margin_class_name: Some("g".to_string()),
        ..Default::default()
    };
    m.change_decoration_options(id, options.clone());
    let stored = m.decoration_options(id).expect("the decoration exists");
    assert_eq!(stored.stickiness, Stickiness::GrowsOnlyWhenTypingAfter);
    // The glyph margin object is created with Monaco's default lane when its class name is set.
    assert_eq!(stored.glyph_margin.as_ref().map(|g| g.position), Some(2));
}

#[test]
fn owner_removal_and_range_queries() {
    let mut m = TextModel::new("0123456789");
    let a = m.delta_decorations(1, &[], &[dec(r(1, 1, 1, 3)), dec(r(1, 6, 1, 8))]);
    let b = m.delta_decorations(2, &[], &[dec(r(1, 2, 1, 4))]);
    let found = m.decorations_in_range(r(1, 1, 1, 3), 1, false, false, false);
    let ids: Vec<u64> = found.iter().map(|(id, _)| *id).collect();
    assert!(ids.contains(&a[0]));
    assert!(!ids.contains(&a[1]));
    assert!(!ids.contains(&b[0]));
    let owned = m.decorations_in_range(r(1, 1, 1, 10), 2, false, false, false);
    assert_eq!(owned.len(), 1);
    m.remove_all_decorations_with_owner(1);
    assert_eq!(m.decoration_range(a[0]), None);
    assert_eq!(m.decoration_range(a[1]), None);
    assert_eq!(m.decoration_range(b[0]), Some(r(1, 2, 1, 4)));
}

#[test]
fn undo_keeps_decorations_on_the_text_they_track() {
    let mut m = TextModel::new("hello world");
    let id = m.delta_decorations(1, &[], &[dec(r(1, 7, 1, 10))])[0];
    m.apply_edits(&[Edit::new(r(1, 1, 1, 1), "XX")], false, &[])
        .unwrap();
    m.push_stack_element();
    m.undo();
    assert_eq!(m.value(), "hello world");
    assert_eq!(m.decoration_range(id), Some(r(1, 7, 1, 10)));
}
