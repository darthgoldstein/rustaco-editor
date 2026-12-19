use rustaco_core::{Position, TextModel};

// Clamping rules copied from Monaco's TextModel._validatePosition.
#[test]
fn line_before_document_maps_to_start() {
    let m = TextModel::new("abc\ndef");
    assert_eq!(
        m.validate_position(Position::new(0, 3)),
        Position::new(1, 1)
    );
    assert_eq!(m.offset_at(Position::new(0, 3)), 0);
}

#[test]
fn line_after_document_maps_to_document_end() {
    let m = TextModel::new("abc\ndef");
    assert_eq!(
        m.validate_position(Position::new(9, 1)),
        Position::new(2, 4)
    );
    assert_eq!(m.offset_at(Position::new(9, 0)), 7);
}

#[test]
fn column_is_clamped_within_its_line() {
    let m = TextModel::new("abc\ndef");
    assert_eq!(
        m.validate_position(Position::new(1, 0)),
        Position::new(1, 1)
    );
    assert_eq!(
        m.validate_position(Position::new(1, 99)),
        Position::new(1, 4)
    );
}
