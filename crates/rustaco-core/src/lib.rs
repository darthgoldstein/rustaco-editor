//! Editing core for Rustaco.
//!
//! Coordinates follow Monaco's conventions: lines and columns are 1-based and
//! columns count UTF-16 code units, so positions produced here can be handed
//! to Monaco-shaped APIs without translation.

mod editor;
mod model;
mod position;

pub use editor::{Editor, Movement};
pub use model::{ContentChange, Edit, EditError, Eol, TextModel};
pub use position::{map_position, Position, Range, Selection};
