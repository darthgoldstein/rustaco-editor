//! Editing core for Ferroedit.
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
pub mod code_action_session;
pub mod colorize;
mod column_select;
pub mod context_menu;
mod cursor;
mod cursor_move;
mod decorations;
mod edit_ops;
mod editor;
mod find;
pub mod find_session;
mod folding;
pub mod format;
mod grapheme;
mod grapheme_table;
pub mod hover;
pub mod hover_session;
pub mod hints;
pub mod hints_session;
pub mod inline_completions;
pub mod inline_session;
mod indent;
pub mod indentation;
pub mod interval_tree;
pub mod js_regex;
mod json_tokens;
pub mod keybindings;
pub mod scroll_command;
pub mod layout;
pub mod line_breaks;
pub mod mouse_session;
pub mod line_tokens;
pub mod color_picker;
pub mod color_session;
pub mod contrib2;
pub mod sticky_session;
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
pub mod rename_session;
pub mod rich_copy;
pub mod semantic_tokens;
mod shared_model;
pub mod goto;
pub mod goto_session;
pub mod quick_access;
pub mod quick_input_session;
pub mod requests;
pub mod suggest;
pub mod suggest_session;
pub mod snippet_session;
mod text_change;
pub mod text_search;
pub mod unicode_table;
pub mod token_theme;
mod tracking;
mod typing;
pub mod view_model;
pub mod widget_layout;
mod unicode_props;
mod word;
pub mod row_moves;
pub mod view_events;
pub mod view_lines;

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
pub use model_api::{first_default_word, FoundDecoration, WordAtPosition};
pub use position::{map_position, Position, Range, Selection};
pub use shared_model::{MAX_CLOSED_HISTORY_BYTES, MAX_CLOSED_MODEL_LENGTH};
pub use tracking::Stickiness;
pub use word::{WordNavigation, WordSegmenter};
