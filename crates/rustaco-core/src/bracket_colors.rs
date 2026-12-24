//! Bracket pair colours (`colorizedBracketPairsDecorationProvider.js` and the queries of `bracketPairsTree.js`): the
//! brackets in a range with their nesting levels, as the decorations that Monaco makes of them.
//!
//! The trees are in `bracket_tree.rs`.

use std::collections::HashMap;

use crate::bracket_tree::{add, length_at, range_between, BracketPairsTree};
use crate::bracket_tree::{Length, Node, NodeKind, TextEdit};
use crate::brackets::{MAX_LEVEL, MAX_TREE_LENGTH};
use crate::model::{ContentChange, TextModel};
use crate::monarch::{bundled_registry, Registry};
use crate::position::Range;

/// `ColorProvider`: the number of class names.
const LEVEL_CLASSES: i64 = 30;

/// A bracket with the decoration Monaco makes of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColoredBracket {
    pub range: Range,
    pub nesting_level: i64,
    pub class_name: String,
}

impl ColoredBracket {
    /// The id of the decoration.
    pub fn id(&self) -> String {
        let (s, e) = (self.range.start, self.range.end);
        format!(
            "bracket[{},{} -> {},{}]-{}",
            s.line, s.column, e.line, e.column, self.nesting_level
        )
    }
}

/// The state of `BracketPairsTextModelPart`.
#[derive(Clone, Debug, Default)]
pub(crate) struct BracketTree {
    /// `bracketsRequested`.
    requested: bool,
    /// Whether Monaco has a `BracketPairsTree` now.
    exists: bool,
    /// The tree, or `None` when it is still to be made. A live model makes it at once, as Monaco does. For another one
    /// its tokens are taken as complete, and they may not be there yet.
    tree: Option<BracketPairsTree>,
}

struct Collector<'a> {
    start: Length,
    end: Length,
    /// `levelPerBracketType`.
    levels: HashMap<&'a str, i64>,
    independent: bool,
    found: Vec<ColoredBracket>,
}

/// How deep a node is: in all pairs, and in the pairs of its own type.
#[derive(Clone, Copy)]
struct Level {
    all: i64,
    same_type: i64,
}

impl<'a> Collector<'a> {
    fn push(&mut self, start: Length, end: Length, level: i64, same_type: i64, invalid: bool) {
        let class_name = if invalid {
            "unexpected-closing-bracket".to_string()
        } else {
            let level = if self.independent { same_type } else { level };
            format!("bracket-highlighting-{}", level % LEVEL_CLASSES)
        };
        self.found.push(ColoredBracket {
            range: range_between(start, end),
            nesting_level: level,
            class_name,
        });
    }

    /// `collectBrackets` with `onlyColorizedBrackets`. The last child that reaches the end of the range is not a call,
    /// so it is not held to the level limit.
    fn collect(
        &mut self,
        mut node: &'a Node,
        mut start: Length,
        mut level: Level,
        parent_is_incomplete: bool,
    ) {
        if level.all > MAX_LEVEL {
            return;
        }
        'node: loop {
            let end = add(start, node.length);
            let mut inside = Level {
                same_type: 0,
                ..level
            };
            let mut pair = None;
            match &node.kind {
                NodeKind::Text => return,
                NodeKind::Unexpected => return self.push(start, end, level.all - 1, 0, true),
                NodeKind::Bracket => {
                    let (all, same_type) = (level.all - 1, level.same_type - 1);
                    return self.push(start, end, all, same_type, parent_is_incomplete);
                }
                NodeKind::List { .. } => {}
                NodeKind::Pair { opening, closing } => {
                    let colorize = closing.as_ref().is_none_or(|c| c.closes_colorized(opening));
                    let step = i64::from(colorize);
                    let same = *self.levels.entry(opening.text()).or_insert(0);
                    self.levels.insert(opening.text(), same + step);
                    inside = Level {
                        all: level.all + step,
                        same_type: same + step,
                    };
                    pair = Some((opening.text(), same, colorize, closing.is_none()));
                }
            }
            let is_open = pair.is_some_and(|p| p.3);
            for child in node.children() {
                let end = add(start, child.length);
                if start <= self.end && end >= self.start {
                    let is_bracket = matches!(child.kind, NodeKind::Bracket);
                    if end >= self.end && !(is_bracket && pair.is_some()) {
                        node = child;
                        // In a list the level of the type stays, for the pairs count it themselves.
                        if pair.is_some() {
                            level = inside;
                        }
                        continue 'node;
                    }
                    if pair.is_none_or(|p| p.2 || p.3) || !is_bracket {
                        self.collect(child, start, inside, is_open);
                    }
                }
                start = end;
            }
            if let Some((text, same, ..)) = pair {
                self.levels.insert(text, same);
            }
            return;
        }
    }
}

impl TextModel {
    /// The decorations of `ColorizedBracketPairsDecorationProvider.getDecorationsInRange`.
    pub fn colored_brackets(
        &mut self,
        reg: &Registry,
        range: Range,
    ) -> Result<Vec<ColoredBracket>, String> {
        let options = self.options().bracket_pair_colorization;
        if !options.enabled {
            return Ok(Vec::new());
        }
        self.request_brackets();
        if !self.brackets.exists {
            return Ok(Vec::new());
        }
        let Some(tree) = self.bracket_pairs(reg)? else {
            return Ok(Vec::new());
        };
        let mut collector = Collector {
            start: length_at(range.start.line, range.start.column),
            end: length_at(range.end.line, range.end.column),
            levels: HashMap::new(),
            independent: options.independent_color_pool_per_bracket_type,
            found: Vec::new(),
        };
        let top = Level {
            all: 0,
            same_type: 0,
        };
        collector.collect(tree.shown(), 0, top, false);
        Ok(collector.found)
    }

    /// `updateBracketPairsTree`: once the brackets were asked for, there is a tree unless the text is too long, and
    /// each time it comes or goes the decorations change.
    fn update_bracket_tree(&mut self) {
        let wanted = self.brackets.requested && self.length() <= MAX_TREE_LENGTH;
        if wanted != self.brackets.exists {
            self.brackets.exists = wanted;
            self.brackets.tree = None;
            if wanted && self.tokens.live {
                // Without the brackets of a broken language definition, the tree is made when it is read, which reports
                // the error.
                self.brackets.tree = BracketPairsTree::new(self, &bundled_registry()).ok();
            }
            self.decorations.fire();
        }
    }

    /// The tree is made again, as after a change of the language or the options.
    pub(crate) fn reset_bracket_tree(&mut self) {
        self.brackets.exists = false;
        self.update_bracket_tree();
    }

    /// `handleContentChanged`.
    pub(crate) fn bracket_text_changed(&mut self, changes: &[ContentChange]) {
        if let Some(tree) = &mut self.brackets.tree {
            tree.queue(&TextEdit::of_changes(changes), false);
        }
    }

    /// `handleDidChangeTokens`: the lines of each range (1-based, with the last one) have new tokens.
    pub(crate) fn bracket_tokens_changed(&mut self, ranges: &[(usize, usize)]) {
        if let Some(tree) = &mut self.brackets.tree {
            let edits: Vec<_> = ranges
                .iter()
                .map(|&(first, last)| TextEdit::of_lines(first, last))
                .collect();
            tree.queue(&edits, true);
        }
        if self.brackets.exists && !self.shows_initial_brackets() {
            self.decorations.fire();
        }
    }

    /// The background tokenization has completed.
    pub(crate) fn bracket_tokens_completed(&mut self) {
        let showed_initial = match &mut self.brackets.tree {
            Some(tree) => tree.show_with_tokens(),
            None => self.brackets.exists,
        };
        if showed_initial {
            self.decorations.fire();
        }
    }

    /// The tokens are taken as complete from now on, which is no event.
    pub(crate) fn assume_bracket_tokens_completed(&mut self) {
        if let Some(tree) = &mut self.brackets.tree {
            tree.show_with_tokens();
        }
    }

    fn shows_initial_brackets(&self) -> bool {
        match &self.brackets.tree {
            Some(tree) => tree.initial.is_some(),
            None => !self.tokens.completed,
        }
    }

    /// Something asks for the brackets, and so for their tree.
    pub(crate) fn request_brackets(&mut self) {
        self.brackets.requested = true;
        self.update_bracket_tree();
    }

    /// The tree with the last changes to the tree that is shown, or `None` when there is none. While the initial
    /// tree is shown and the tokens are still coming, the tree with tokens is left with its edits queued.
    pub(crate) fn bracket_pairs(
        &mut self,
        reg: &Registry,
    ) -> Result<Option<&BracketPairsTree>, String> {
        self.bracket_pairs_flushed(reg, false)
    }

    /// The tree with the last changes absorbed into the tree with tokens, for a query that reads that tree.
    pub(crate) fn bracket_pairs_with_tokens(
        &mut self,
        reg: &Registry,
    ) -> Result<Option<&BracketPairsTree>, String> {
        self.bracket_pairs_flushed(reg, true)
    }

    fn bracket_pairs_flushed(
        &mut self,
        reg: &Registry,
        with_tokens: bool,
    ) -> Result<Option<&BracketPairsTree>, String> {
        if !self.brackets.exists {
            return Ok(None);
        }
        self.finish_assumed_tokens(reg).map_err(|e| e.to_string())?;
        let tree = match self.brackets.tree.take() {
            Some(mut tree) => {
                let result = if with_tokens {
                    tree.flush_with_tokens(self, reg)
                } else {
                    tree.flush_shown(self, reg)
                };
                self.brackets.tree = Some(tree);
                result?;
                return Ok(self.brackets.tree.as_ref());
            }
            None => BracketPairsTree::new(self, reg)?,
        };
        Ok(Some(self.brackets.tree.insert(tree)))
    }
}
