//! Bracket pair colours (`colorizedBracketPairsDecorationProvider.js` and the queries of `bracketPairsTree.js`): the
//! brackets in a range with their nesting levels, as the decorations that Monaco makes of them.
//!
//! Monaco keeps two trees while a model is not tokenized to its end: one of the text as it was when the brackets were
//! first asked for, which it shows, and one that follows the tokens. The first goes once the background tokenization
//! completes. The port keeps the brackets of each line for both cases, and builds the tree again after a change.

use std::collections::HashMap;
use std::rc::Rc;

use crate::brackets::{self, offset, Hit, Kind, MAX_DEPTH, MAX_TREE_LENGTH};
use crate::model::TextModel;
use crate::monarch::Registry;
use crate::position::{Position, Range};

/// The level that `collectBrackets` does not go below.
const MAX_LEVEL: i64 = 200;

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
    /// The tree of a version of the text, a state of its tokens, and whether they are complete.
    tree: Option<((u64, u64, bool), Rc<Node>)>,
}

#[derive(Debug)]
struct Node {
    start: i64,
    end: i64,
    content: Content,
}

#[derive(Debug)]
enum Content {
    Text,
    Unexpected,
    Bracket,
    List(Vec<Node>),
    Pair {
        opening: Rc<Kind>,
        closing: Option<Rc<Kind>>,
        /// The opening bracket, the list inside, and the closing bracket.
        children: Vec<Node>,
    },
}

enum TokenKind {
    Text,
    Bracket(Rc<Kind>),
}

struct Token {
    start: i64,
    end: i64,
    kind: TokenKind,
}

/// `Parser`, which reads every bracket of the document.
struct Parser {
    tokens: Vec<Token>,
    next: usize,
}

impl Parser {
    fn parse_list(&mut self, opened: &[u32], depth: usize) -> Vec<Node> {
        let mut items = Vec::new();
        while let Some(token) = self.tokens.get(self.next) {
            let (start, end) = (token.start, token.end);
            let leaf = |content| Node {
                start,
                end,
                content,
            };
            let kind = match &token.kind {
                TokenKind::Text => {
                    self.next += 1;
                    items.push(leaf(Content::Text));
                    continue;
                }
                TokenKind::Bracket(kind) => kind.clone(),
            };
            if kind.closing {
                if brackets::intersects(&kind.ids, opened) {
                    break;
                }
                self.next += 1;
                items.push(leaf(Content::Unexpected));
                continue;
            }
            self.next += 1;
            if depth >= MAX_DEPTH {
                items.push(leaf(Content::Text));
                continue;
            }
            items.push(self.parse_pair(kind, start, end, opened, depth));
        }
        items
    }

    fn parse_pair(
        &mut self,
        kind: Rc<Kind>,
        start: i64,
        end: i64,
        opened: &[u32],
        depth: usize,
    ) -> Node {
        let mut inside = opened.to_vec();
        if !inside.contains(&kind.id) {
            inside.push(kind.id);
        }
        let mut children = vec![Node {
            start,
            end,
            content: Content::Bracket,
        }];
        let list = self.parse_list(&inside, depth + 1);
        let mut last = end;
        if let (Some(first), Some(end)) = (list.first(), list.last()) {
            last = end.end;
            children.push(Node {
                start: first.start,
                end: last,
                content: Content::List(list),
            });
        }
        let mut closing = None;
        if let Some(token) = self.tokens.get(self.next) {
            if let TokenKind::Bracket(k) = &token.kind {
                if k.closing && (k.id == kind.id || brackets::intersects(&k.ids, &kind.ids)) {
                    closing = Some(k.clone());
                    last = token.end;
                    children.push(Node {
                        start: token.start,
                        end: token.end,
                        content: Content::Bracket,
                    });
                    self.next += 1;
                }
            }
        }
        Node {
            start,
            end: last,
            content: Content::Pair {
                opening: kind,
                closing,
                children,
            },
        }
    }
}

struct Collector<'a> {
    start: i64,
    end: i64,
    /// `levelPerBracketType`.
    levels: HashMap<&'a str, i64>,
    independent: bool,
    found: Vec<ColoredBracket>,
}

impl<'a> Collector<'a> {
    fn push(&mut self, node: &Node, level: i64, same_type_level: i64, invalid: bool) {
        let position =
            |at: i64| Position::new((at >> 26) as usize + 1, (at & ((1 << 26) - 1)) as usize + 1);
        let class_name = if invalid {
            "unexpected-closing-bracket".to_string()
        } else {
            let level = if self.independent {
                same_type_level
            } else {
                level
            };
            format!("bracket-highlighting-{}", level % LEVEL_CLASSES)
        };
        self.found.push(ColoredBracket {
            range: Range::new(position(node.start), position(node.end)),
            nesting_level: level,
            class_name,
        });
    }

    /// `collectBrackets` with `onlyColorizedBrackets`. The last child that reaches the end of the range is not a call,
    /// so it is not held to the level limit.
    fn collect(
        &mut self,
        mut node: &'a Node,
        mut level: i64,
        mut same_type_level: i64,
        parent_is_incomplete: bool,
    ) {
        if level > MAX_LEVEL {
            return;
        }
        'node: loop {
            match &node.content {
                Content::Text => return,
                Content::Unexpected => return self.push(node, level - 1, 0, true),
                Content::Bracket => {
                    return self.push(node, level - 1, same_type_level - 1, parent_is_incomplete)
                }
                Content::List(children) => {
                    for child in children {
                        if child.start <= self.end && child.end >= self.start {
                            if child.end >= self.end {
                                node = child;
                                continue 'node;
                            }
                            self.collect(child, level, 0, false);
                        }
                    }
                    return;
                }
                Content::Pair {
                    opening,
                    closing,
                    children,
                } => {
                    let colorize = closing.as_ref().is_none_or(|c| c.closes_colorized(opening));
                    let step = i64::from(colorize);
                    let same = *self.levels.entry(opening.text()).or_insert(0);
                    self.levels.insert(opening.text(), same + step);
                    for child in children {
                        if child.start > self.end || child.end < self.start {
                            continue;
                        }
                        let is_bracket = matches!(child.content, Content::Bracket);
                        if child.end >= self.end && !is_bracket {
                            node = child;
                            level += step;
                            same_type_level = same + step;
                            continue 'node;
                        }
                        if colorize || !is_bracket || closing.is_none() {
                            self.collect(child, level + step, same + step, closing.is_none());
                        }
                    }
                    self.levels.insert(opening.text(), same);
                    return;
                }
            }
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
        self.brackets.requested = true;
        self.update_bracket_tree();
        if !self.brackets.exists {
            return Ok(Vec::new());
        }
        let tree = self.bracket_tree(reg)?;
        let at = |p: Position| offset(p.line - 1, p.column as i64 - 1);
        let mut collector = Collector {
            start: at(range.start),
            end: at(range.end),
            levels: HashMap::new(),
            independent: options.independent_color_pool_per_bracket_type,
            found: Vec::new(),
        };
        collector.collect(&tree, 0, 0, false);
        Ok(collector.found)
    }

    /// `updateBracketPairsTree`: once the brackets were asked for, there is a tree unless the text is too long, and
    /// each time it comes or goes the decorations change.
    fn update_bracket_tree(&mut self) {
        let wanted = self.brackets.requested && self.length() <= MAX_TREE_LENGTH;
        if wanted != self.brackets.exists {
            self.brackets.exists = wanted;
            self.brackets.tree = None;
            self.tokens.forget_initial_hits();
            self.decorations.fire();
        }
    }

    /// The tree is made again, as after a change of the language or the options.
    pub(crate) fn reset_bracket_tree(&mut self) {
        self.brackets.exists = false;
        self.update_bracket_tree();
    }

    /// Lines have new tokens, or the background tokenization has completed (`completed`).
    pub(crate) fn bracket_tokens_changed(&mut self, completed: bool) {
        if self.brackets.exists && (completed || self.tokens.completed) {
            self.decorations.fire();
        }
    }

    fn bracket_tree_key(&self) -> (u64, u64, bool) {
        (self.version_id(), self.tokens.epoch, self.tokens.completed)
    }

    fn bracket_tree(&mut self, reg: &Registry) -> Result<Rc<Node>, String> {
        let key = self.bracket_tree_key();
        if let Some((_, tree)) = self.brackets.tree.as_ref().filter(|(k, _)| *k == key) {
            return Ok(tree.clone());
        }
        let mut tokens = Vec::new();
        let mut last = 0;
        let text = |start: i64, end: i64| Token {
            start,
            end,
            kind: TokenKind::Text,
        };
        for line in 1..=self.line_count() {
            for hit in self.shown_hits(reg, line)?.iter() {
                let (start, end) = hit.offsets(line);
                if start > last {
                    tokens.push(text(last, start));
                }
                tokens.push(Token {
                    start,
                    end,
                    kind: TokenKind::Bracket(hit.kind.clone()),
                });
                last = end;
            }
        }
        let end = self.end_position();
        let end = offset(end.line - 1, end.column as i64 - 1);
        if end > last {
            tokens.push(text(last, end));
        }
        let mut parser = Parser { tokens, next: 0 };
        let tree = Rc::new(Node {
            start: 0,
            end,
            content: Content::List(parser.parse_list(&[], 0)),
        });
        // Reading the lines may have tokenized them.
        self.brackets.tree = Some((self.bracket_tree_key(), tree.clone()));
        Ok(tree)
    }

    /// The brackets of a line in the tree that Monaco shows.
    fn shown_hits(&mut self, reg: &Registry, line: usize) -> Result<Rc<Vec<Hit>>, String> {
        if self.tokens.completed {
            return brackets::line_hits(self, reg, line);
        }
        if let Some(hits) = self.initial_line_hits(line) {
            return Ok(hits);
        }
        let hits = brackets::scan_model_line(self, reg, line)?;
        self.store_initial_line_hits(line, hits.clone());
        Ok(hits)
    }
}
