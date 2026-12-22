//! Editing core for Rustaco.
//!
//! Coordinates follow Monaco's conventions: lines and columns are 1-based and
//! columns count UTF-16 code units, so positions produced here can be handed
//! to Monaco-shaped APIs without translation.

mod actions;
mod auto_indent;
mod brackets;
mod clipboard;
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
mod json_tokens;
pub mod language_config;
mod language_support;
mod lines;
pub mod markers;
mod model;
pub mod model_options;
pub mod model_registry;
pub mod model_tokens;
pub mod monarch;
mod move_lines;
mod paste;
mod piece_tree;
mod position;
mod text_change;
pub mod text_search;
mod token_theme;
mod tracking;
mod typing;
mod unicode_props;
mod word;

pub use actions::{ActionArgs, ContributionOptions, MatchMode};
pub use clipboard::CopyData;
pub use column_select::ColumnMove;
pub use cursor::{
    AutoClose, AutoCloseEdit, AutoSurround, Command, CursorConfig, CursorState, Cursors,
    SelectionStartKind,
};
pub use cursor_move::{CursorMoveArgs, CursorMoveDirection, CursorMoveUnit};
pub use decorations::{
    DecorationOptions, FontChange, GlyphMarginOptions, InjectedTextOptions, LineHeightChange,
    MinimapOptions, ModelEvent, NewDecoration, OverviewRulerOptions,
};
pub use editor::{Editor, Movement};
pub use lines::Locale;
pub use model::{
    units, units_to_string, ContentChange, Edit, EditError, Eol, HistoryResult, TextModel,
};
pub use position::{map_position, Position, Range, Selection};
pub use tracking::Stickiness;
pub use word::{WordNavigation, WordSegmenter};
