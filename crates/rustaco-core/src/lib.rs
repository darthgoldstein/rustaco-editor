//! Editing core for Rustaco.
//!
//! Coordinates follow Monaco's conventions: lines and columns are 1-based and
//! columns count UTF-16 code units, so positions produced here can be handed
//! to Monaco-shaped APIs without translation.

mod actions;
mod auto_indent;
mod bracket_colors;
mod bracket_tree;
mod brackets;
mod clipboard;
pub mod code_action;
pub mod colorize;
mod column_select;
mod cursor;
mod cursor_move;
mod decorations;
mod edit_ops;
mod editor;
mod find;
mod folding;
pub mod format;
mod grapheme;
mod grapheme_table;
pub mod hover;
pub mod hints;
pub mod inline_completions;
mod indent;
pub mod indentation;
pub mod interval_tree;
pub mod js_regex;
mod json_tokens;
pub mod line_tokens;
pub mod color_picker;
pub mod contrib2;
pub mod debounce;
pub mod links;
pub mod language_config;
pub mod language_selector;
mod language_detection;
mod language_support;
mod lines;
pub mod markers;
pub mod misc;
mod model;
mod model_api;
pub mod model_options;
pub mod model_registry;
pub mod model_tokens;
pub mod monarch;
mod move_lines;
mod paste;
mod piece_tree;
mod position;
pub mod rename;
pub mod semantic_tokens;
mod shared_model;
pub mod goto;
pub mod quick_access;
pub mod suggest;
mod text_change;
pub mod text_search;
pub mod unicode_table;
pub mod token_theme;
mod tracking;
mod typing;
pub mod view_model;
mod unicode_props;
mod word;

pub use actions::{ActionArgs, ContributionOptions, MatchMode, Reason};
pub use bracket_colors::ColoredBracket;
pub use clipboard::CopyData;
pub use column_select::ColumnMove;
pub use cursor::{
    AutoClose, AutoCloseEdit, AutoSurround, Command, CursorConfig, CursorState, Cursors,
    SelectionStartKind,
};
pub use cursor_move::{CursorMoveArgs, CursorMoveDirection, CursorMoveUnit};
pub use decorations::{
    DecorationKind, DecorationOptions, FontChange, GlyphMarginOptions, InjectedTextOptions,
    LineHeightChange, MinimapOptions, ModelEvent, NewDecoration, OverviewRulerOptions,
};
pub use editor::{Editor, Movement};
pub use find::{
    is_find_action, AutoScope, FindArgs, FindChange, FindFocus, FindOptions, FindOutcome,
    FindState, SeedMode, MATCHES_LIMIT,
};
pub use folding::{
    is_folding_action, FoldingArgs, FoldingOptions, FoldingOutcome, ProviderRange,
    ShowFoldingControls,
};
pub use lines::Locale;
pub use model::{
    units, units_to_string, Applied, ContentChange, ContentEvent, Edit, EditError, Eol,
    HistoryResult, ReverseEdit, TextModel,
};
pub use model_api::{FoundDecoration, WordAtPosition};
pub use position::{map_position, Position, Range, Selection};
pub use shared_model::{MAX_CLOSED_HISTORY_BYTES, MAX_CLOSED_MODEL_LENGTH};
pub use tracking::Stickiness;
pub use word::{WordNavigation, WordSegmenter};
