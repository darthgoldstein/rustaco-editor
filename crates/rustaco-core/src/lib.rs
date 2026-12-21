//! Editing core for Rustaco.
//!
//! Coordinates follow Monaco's conventions: lines and columns are 1-based and
//! columns count UTF-16 code units, so positions produced here can be handed
//! to Monaco-shaped APIs without translation.

mod auto_indent;
mod column_select;
mod cursor;
mod cursor_move;
mod decorations;
mod edit_ops;
mod editor;
mod grapheme;
mod grapheme_table;
mod indent;
pub mod indentation;
pub mod interval_tree;
pub mod js_regex;
pub mod language_config;
pub mod markers;
mod model;
pub mod model_options;
pub mod model_registry;
pub mod model_tokens;
pub mod monarch;
mod paste;
mod piece_tree;
mod position;
mod text_change;
pub mod text_search;
mod tracking;
mod unicode_props;
mod word;

pub use column_select::ColumnMove;
pub use cursor::{Command, CursorConfig, CursorState, Cursors, SelectionStartKind};
pub use cursor_move::{CursorMoveArgs, CursorMoveDirection, CursorMoveUnit};
pub use decorations::{
    DecorationOptions, FontChange, GlyphMarginOptions, InjectedTextOptions, LineHeightChange,
    MinimapOptions, ModelEvent, NewDecoration, OverviewRulerOptions,
};
pub use editor::{Editor, Movement};
pub use model::{
    units, units_to_string, ContentChange, Edit, EditError, Eol, HistoryResult, TextModel,
};
pub use position::{map_position, Position, Range, Selection};
pub use tracking::Stickiness;
pub use word::WordNavigation;
