//! The bracket pair tree of a text (`model/bracketPairsTextModelPart/bracketPairsTree`): a tree of the pairs, whose
//! lists are (2,3)-trees, and the parser that makes it again after an edit from the parts that the edit left alone.
//!
//! The parts are kept even where a parse of the whole text would give other brackets, because the tokens of a line may
//! have changed without a word to the tree. The colours right after an edit depend on it.

use std::cell::RefCell;
use std::rc::Rc;

use crate::brackets::{Kind, TreeBrackets};
use crate::language_support::LanguageSupport;
use crate::model::{ContentChange, TextModel};
use crate::model_tokens::LineTokenList;
use crate::monarch::Registry;
use crate::position::{Position, Range};
use crate::token_theme::{self, STD_OTHER};

/// `parseChild`: an opening bracket at a level above this is text.
const MAX_PARSE_LEVEL: usize = 300;

/// The text that a node covers, or a position (`length.js`): the number of lines, and then of columns.
pub(crate) type Length = i64;

const COLUMN_BITS: u32 = 26;

pub(crate) fn to_length(lines: i64, columns: i64) -> Length {
    (lines << COLUMN_BITS) + columns
}

fn lines_of(length: Length) -> i64 {
    length >> COLUMN_BITS
}

fn columns_of(length: Length) -> i64 {
    length - (lines_of(length) << COLUMN_BITS)
}

pub(crate) fn add(a: Length, b: Length) -> Length {
    if lines_of(b) > 0 {
        to_length(lines_of(a), 0) + b
    } else {
        a + b
    }
}

/// `lengthDiffNonNegative`.
fn distance(from: Length, to: Length) -> Length {
    if to <= from {
        0
    } else if lines_of(from) == lines_of(to) {
        to - from
    } else {
        to_length(lines_of(to) - lines_of(from), columns_of(to))
    }
}

/// `positionToLength`. The column may be 0.
pub(crate) fn length_at(line: usize, column: usize) -> Length {
    to_length(line as i64 - 1, column as i64 - 1)
}

fn length_of(position: Position) -> Length {
    length_at(position.line, position.column)
}

/// `lengthsToRange`.
pub(crate) fn range_between(start: Length, end: Length) -> Range {
    let position = |at| Position::new(lines_of(at) as usize + 1, columns_of(at) as usize + 1);
    Range::new(position(start), position(end))
}

/// `lengthOfString`.
fn length_of_text(text: &[u16]) -> Length {
    let (mut lines, mut start) = (0, 0);
    for (i, &unit) in text.iter().enumerate() {
        let is_crlf = unit == u16::from(b'\r') && text.get(i + 1) == Some(&u16::from(b'\n'));
        if (unit == u16::from(b'\n') || unit == u16::from(b'\r')) && !is_crlf {
            lines += 1;
            start = i + 1;
        }
    }
    to_length(lines, (text.len() - start) as i64)
}

/// The ids of opening brackets (`SmallImmutableSet`). `None` is the empty set.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ids(Option<Rc<[u32]>>);

impl Ids {
    pub(crate) fn new(ids: &[u32]) -> Ids {
        Ids((!ids.is_empty()).then(|| ids.into()))
    }

    fn slice(&self) -> &[u32] {
        self.0.as_deref().unwrap_or_default()
    }

    fn merge(&self, other: &Ids) -> Ids {
        let (a, b) = (self.slice(), other.slice());
        if b.iter().all(|id| a.contains(id)) {
            return self.clone();
        }
        if a.iter().all(|id| b.contains(id)) {
            return other.clone();
        }
        let mut all = a.to_vec();
        all.extend(b.iter().filter(|id| !a.contains(id)));
        Ids(Some(all.into()))
    }

    pub(crate) fn intersects(&self, other: &Ids) -> bool {
        self.slice().iter().any(|id| other.slice().contains(id))
    }
}

/// `AstNodeKind`.
#[derive(Clone, Debug)]
pub(crate) enum NodeKind {
    Text,
    Bracket,
    /// The opening bracket, then the list or node inside, and the closing bracket.
    Pair {
        opening: Rc<Kind>,
        closing: Option<Rc<Kind>>,
    },
    /// A closing bracket that closes nothing.
    Unexpected,
    /// Two or three nodes of the height below. Only the list of an empty text has none, and the height 0.
    List {
        height: u32,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub(crate) length: Length,
    /// `missingOpeningBracketIds`: the openings that the unexpected closing brackets inside would close.
    pub(crate) missing: Ids,
    pub(crate) kind: NodeKind,
    children: [Option<Rc<Node>>; 3],
}

impl Node {
    fn leaf(length: Length, kind: NodeKind) -> Rc<Node> {
        Rc::new(Node {
            length,
            missing: Ids::default(),
            kind,
            children: Default::default(),
        })
    }

    pub(crate) fn bracket(kind: &Kind) -> Rc<Node> {
        let length = kind.text().encode_utf16().count() as i64;
        Node::leaf(length, NodeKind::Bracket)
    }

    fn pair(
        opening: (Rc<Kind>, Rc<Node>),
        child: Option<Rc<Node>>,
        closing: Option<(Rc<Kind>, Rc<Node>)>,
    ) -> Rc<Node> {
        let (closing, closing_node) = closing.unzip();
        let children = [Some(opening.1), child, closing_node];
        let length = children.iter().flatten().fold(0, |l, c| add(l, c.length));
        Rc::new(Node {
            length,
            missing: children[1]
                .as_ref()
                .map_or(Ids::default(), |c| c.missing.clone()),
            kind: NodeKind::Pair {
                opening: opening.0,
                closing,
            },
            children,
        })
    }

    /// `ListAstNode.create23`.
    fn list(first: Rc<Node>, second: Rc<Node>, third: Option<Rc<Node>>) -> Rc<Node> {
        let mut node = Node {
            length: 0,
            missing: Ids::default(),
            kind: NodeKind::List {
                height: first.height() + 1,
            },
            children: [Some(first), Some(second), third],
        };
        node.children_changed();
        Rc::new(node)
    }

    /// `handleChildrenChanged`.
    fn children_changed(&mut self) {
        let mut length = 0;
        let mut missing = Ids::default();
        for child in self.children.iter().flatten() {
            length = add(length, child.length);
            missing = missing.merge(&child.missing);
        }
        self.length = length;
        self.missing = missing;
    }

    /// `listHeight`.
    fn height(&self) -> u32 {
        match self.kind {
            NodeKind::List { height } => height,
            _ => 0,
        }
    }

    pub(crate) fn children(&self) -> impl Iterator<Item = &Rc<Node>> {
        self.children.iter().flatten()
    }

    /// The next child after `index`, with its index (`getNextChildIdx`).
    fn child_from(&self, index: usize) -> Option<(usize, Rc<Node>)> {
        (index..3).find_map(|i| Some((i, self.children[i].clone()?)))
    }

    fn can_be_reused(&self, opened: &Ids) -> bool {
        match &self.kind {
            NodeKind::Text => true,
            // Its pair may be used again.
            NodeKind::Bracket => false,
            NodeKind::Unexpected => !opened.intersects(&self.missing),
            // A pair without a closing bracket ends where the text or the pair around it ends.
            NodeKind::Pair { closing, .. } => {
                closing.is_some() && !opened.intersects(&self.missing)
            }
            NodeKind::List { .. } => {
                !opened.intersects(&self.missing)
                    && self
                        .children()
                        .last()
                        .is_some_and(|c| c.can_be_reused(opened))
            }
        }
    }
}

/// `concat23TreesOfSameHeight`.
fn concat_same_height(mut items: Vec<Rc<Node>>) -> Option<Rc<Node>> {
    while items.len() > 3 {
        let count = items.len();
        let mut rest = items.into_iter();
        let mut parents = Vec::with_capacity(count / 2);
        for i in 0..count / 2 {
            let (Some(first), Some(second)) = (rest.next(), rest.next()) else {
                break;
            };
            let third = if i * 2 + 3 == count {
                rest.next()
            } else {
                None
            };
            parents.push(Node::list(first, second, third));
        }
        items = parents;
    }
    let mut items = items.into_iter();
    let first = items.next()?;
    Some(match items.next() {
        Some(second) => Node::list(first, second, items.next()),
        None => first,
    })
}

/// `concat23Trees`: the nodes may have different heights.
fn concat_trees(items: Vec<Rc<Node>>) -> Option<Rc<Node>> {
    let mut runs: Vec<Vec<Rc<Node>>> = Vec::new();
    for item in items {
        match runs.last_mut() {
            Some(run) if run[0].height() == item.height() => run.push(item),
            _ => runs.push(vec![item]),
        }
    }
    let mut runs = runs.into_iter().filter_map(concat_same_height);
    let mut first = runs.next()?;
    let Some(mut second) = runs.next() else {
        return Some(first);
    };
    for item in runs {
        // Prefers to join the lower trees.
        if first.height().abs_diff(second.height()) <= second.height().abs_diff(item.height()) {
            first = concat(first, second);
            second = item;
        } else {
            second = concat(second, item);
        }
    }
    Some(concat(first, second))
}

fn concat(mut first: Rc<Node>, mut second: Rc<Node>) -> Rc<Node> {
    if first.height() == second.height() {
        return Node::list(first, second, None);
    }
    if first.height() > second.height() {
        return match append(&mut first, second) {
            Some(rest) => Node::list(first, rest, None),
            None => first,
        };
    }
    match prepend(&mut second, first) {
        Some(rest) => Node::list(rest, second, None),
        None => second,
    }
}

/// Adds a node of a lower height at the end of a list. When the list is full, it answers the node that comes after it.
fn append(list: &mut Rc<Node>, node: Rc<Node>) -> Option<Rc<Node>> {
    let list = Rc::make_mut(list);
    let last = if list.children[2].is_some() { 2 } else { 1 };
    let mut added = Some(node);
    if let (Some(child), Some(node)) = (&mut list.children[last], added.take()) {
        added = if node.height() == child.height() {
            Some(node)
        } else {
            append(child, node)
        };
    }
    let mut rest = None;
    if let Some(added) = added {
        match list.children[2].take() {
            Some(third) => rest = Some(Node::list(third, added, None)),
            None => list.children[2] = Some(added),
        }
    }
    list.children_changed();
    rest
}

/// `append` at the start.
fn prepend(list: &mut Rc<Node>, node: Rc<Node>) -> Option<Rc<Node>> {
    let list = Rc::make_mut(list);
    let mut added = Some(node);
    if let (Some(child), Some(node)) = (&mut list.children[0], added.take()) {
        added = if node.height() == child.height() {
            Some(node)
        } else {
            prepend(child, node)
        };
    }
    let mut rest = None;
    if let Some(added) = added {
        if list.children[2].is_some() {
            if let Some(first) = list.children[0].take() {
                rest = Some(Node::list(added, first, None));
            }
            list.children.rotate_left(1);
        } else {
            list.children.rotate_right(1);
            list.children[0] = Some(added);
        }
    }
    list.children_changed();
    rest
}

/// A text that was replaced (`TextEditInfo`), in the offsets before all edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextEdit {
    start: Length,
    end: Length,
    new_length: Length,
}

impl TextEdit {
    /// `fromModelContentChanges`: the changes of an event go upwards, and the edits go downwards.
    pub(crate) fn of_changes(changes: &[ContentChange]) -> Vec<TextEdit> {
        let edit = |c: &ContentChange| TextEdit {
            start: length_of(c.range.start),
            end: length_of(c.range.end),
            new_length: length_of_text(&c.text),
        };
        changes.iter().rev().map(edit).collect()
    }

    /// The lines from `first` to `last` (1-based) have new tokens.
    pub(crate) fn of_lines(first: usize, last: usize) -> TextEdit {
        TextEdit {
            start: to_length(first as i64 - 1, 0),
            end: to_length(last as i64, 0),
            new_length: to_length((last - first + 1) as i64, 0),
        }
    }
}

/// A part of the text, changed or not, with its length before and after (`LengthMapping`).
#[derive(Clone, Copy)]
struct Mapping {
    modified: bool,
    before: Length,
    after: Length,
}

impl Mapping {
    fn same(length: Length) -> Mapping {
        Mapping {
            modified: false,
            before: length,
            after: length,
        }
    }

    fn split_at(self, after: Length) -> (Mapping, Option<Mapping>) {
        let rest = distance(after, self.after);
        if rest == 0 {
            return (self, None);
        }
        if !self.modified {
            return (Mapping::same(after), Some(Mapping::same(rest)));
        }
        let part = |before, after| Mapping {
            modified: true,
            before,
            after,
        };
        (part(self.before, after), Some(part(0, rest)))
    }

    fn of_edits(edits: &[TextEdit]) -> Vec<Mapping> {
        let mut result = Vec::new();
        let mut last = 0;
        for edit in edits {
            let space = distance(last, edit.start);
            if space != 0 {
                result.push(Mapping::same(space));
            }
            result.push(Mapping {
                modified: true,
                before: distance(edit.start, edit.end),
                after: edit.new_length,
            });
            last = edit.end;
        }
        result
    }
}

/// `combineTextEditInfos`: two groups of edits, the second made on the text after the first, as one group.
fn combine_edits(first: &[TextEdit], second: &[TextEdit]) -> Vec<TextEdit> {
    if first.is_empty() {
        return second.to_vec();
    }
    if second.is_empty() {
        return first.to_vec();
    }
    let mut result: Vec<TextEdit> = Vec::new();
    let mut push = |start: Length, end: Length, new_length: Length| match result.last_mut() {
        Some(last) if last.end == start => {
            last.end = end;
            last.new_length = add(last.new_length, new_length);
        }
        _ => result.push(TextEdit {
            start,
            end,
            new_length,
        }),
    };
    let mut before = Mapping::of_edits(first).into_iter();
    let mut current = before.next();
    let mut offset = 0;
    let mut pass = |part: Mapping, offset: &mut Length| {
        let start = *offset;
        *offset = add(start, part.before);
        if part.modified {
            push(start, *offset, part.after);
        }
    };
    for mapping in Mapping::of_edits(second) {
        // The parts of the first group that make up this part of the second.
        let mut wanted = mapping.before;
        let mut parts = Vec::new();
        while let Some(part) = current.filter(|_| wanted != 0) {
            let (part, rest) = part.split_at(wanted);
            parts.push(part);
            wanted = distance(part.after, wanted);
            current = rest.or_else(|| before.next());
        }
        if wanted != 0 {
            parts.push(Mapping::same(wanted));
        }
        if mapping.modified {
            let length = parts.iter().fold(0, |l, p| add(l, p.before));
            pass(
                Mapping {
                    modified: true,
                    before: length,
                    after: mapping.after,
                },
                &mut offset,
            );
        } else {
            for part in parts {
                pass(part, &mut offset);
            }
        }
    }
    for part in current.into_iter().chain(before) {
        pass(part, &mut offset);
    }
    result
}

/// `BeforeEditPositionMapper`: where an offset was before the edits. The offsets must not go back.
struct PositionMapper {
    edits: Vec<TextEdit>,
    next: usize,
    line_delta: i64,
    column_delta: i64,
    /// The line before the edits that `column_delta` holds for.
    delta_line: i64,
}

impl PositionMapper {
    fn new(edits: &[TextEdit]) -> PositionMapper {
        PositionMapper {
            edits: edits.to_vec(),
            next: 0,
            line_delta: 0,
            column_delta: 0,
            delta_line: -1,
        }
    }

    fn before_change(&mut self, offset: Length) -> Length {
        self.skip_edits(offset);
        let line = lines_of(offset) - self.line_delta;
        let delta = if line == self.delta_line {
            self.column_delta
        } else {
            0
        };
        to_length(line, columns_of(offset) - delta)
    }

    /// `None` when there is no edit after the offset.
    fn distance_to_next_change(&mut self, offset: Length) -> Option<Length> {
        self.skip_edits(offset);
        let edit = self.edits.get(self.next)?;
        Some(distance(offset, self.to_current(edit.start)))
    }

    fn to_current(&self, old: Length) -> Length {
        let delta = if lines_of(old) == self.delta_line {
            self.column_delta
        } else {
            0
        };
        to_length(lines_of(old) + self.line_delta, columns_of(old) + delta)
    }

    fn skip_edits(&mut self, offset: Length) {
        while let Some(&edit) = self.edits.get(self.next) {
            let end = self.to_current(add(edit.start, edit.new_length));
            if end > offset {
                break;
            }
            self.next += 1;
            let old_end = self.to_current(edit.end);
            let line = lines_of(edit.end);
            let previous = if self.delta_line == line {
                self.column_delta
            } else {
                0
            };
            self.line_delta += lines_of(end) - lines_of(old_end);
            self.column_delta = previous + columns_of(end) - columns_of(old_end);
            self.delta_line = line;
        }
    }
}

/// `NodeReader`: the longest node at an offset of a tree. The offsets must not go back.
struct NodeReader {
    /// The nodes from the root to the next one, with their starts.
    nodes: Vec<(Rc<Node>, Length)>,
    /// The index of each of them but the root in the node before it.
    indexes: Vec<usize>,
}

impl NodeReader {
    fn new(root: Rc<Node>) -> NodeReader {
        NodeReader {
            nodes: vec![(root, 0)],
            indexes: Vec::new(),
        }
    }

    fn longest_at(&mut self, offset: Length, accepts: impl Fn(&Node) -> bool) -> Option<Rc<Node>> {
        loop {
            let (node, start) = self.nodes.last()?.clone();
            if offset < start {
                return None;
            }
            if start < offset {
                if add(start, node.length) <= offset || !self.descend(&node, start) {
                    self.advance();
                }
            } else if accepts(&node) {
                self.advance();
                return Some(node);
            } else if !self.descend(&node, start) {
                self.advance();
                return None;
            }
        }
    }

    fn descend(&mut self, node: &Node, start: Length) -> bool {
        let Some((index, child)) = node.child_from(0) else {
            return false;
        };
        self.nodes.push((child, start));
        self.indexes.push(index);
        true
    }

    /// `nextNodeAfterCurrent`.
    fn advance(&mut self) {
        while let Some((node, start)) = self.nodes.pop() {
            let (Some(index), Some((parent, _))) = (self.indexes.pop(), self.nodes.last()) else {
                return;
            };
            if let Some((next, child)) = parent.child_from(index + 1) {
                self.nodes.push((child, add(start, node.length)));
                self.indexes.push(next);
                return;
            }
        }
    }
}

/// A token of the bracket parser: a text, or a bracket.
#[derive(Clone)]
struct Token {
    node: Rc<Node>,
    kind: Option<Rc<Kind>>,
}

impl Token {
    fn text(length: Length) -> Token {
        Token {
            node: Node::leaf(length, NodeKind::Text),
            kind: None,
        }
    }
}

trait Tokenizer {
    fn offset(&self) -> Length;
    fn read(&mut self) -> Result<Option<Token>, String>;
    fn peek(&mut self) -> Result<Option<Token>, String>;
    fn skip(&mut self, length: Length);
}

/// `FastTokenizer`: every bracket of the language in the text, for a text without tokens.
struct FastTokenizer {
    tokens: Vec<Token>,
    next: usize,
}

impl FastTokenizer {
    fn new(model: &TextModel, brackets: &TreeBrackets) -> FastTokenizer {
        let mut tokens = Vec::new();
        let mut last = 0;
        let end = length_of(model.end_position());
        if brackets.regex.is_some() {
            // One buffer for every line: a large file is scanned line by line without allocating per line.
            let mut text = Vec::new();
            'text: for line in 1..=model.line_count() {
                model.line_content_units_into(line, &mut text);
                let mut at = 0;
                while let Some((found_start, found_end, token)) = brackets.find(&text, at) {
                    let start = length_at(line, found_start + 1);
                    if last != start {
                        tokens.push(Token::text(diff(last, start)));
                    }
                    // A bracket whose configuration has capital letters is not found, and ends the text.
                    let Some(token) = token else {
                        return FastTokenizer { tokens, next: 0 };
                    };
                    tokens.push(token);
                    last = length_at(line, found_end + 1);
                    at = found_end;
                    if found_end == found_start {
                        break 'text;
                    }
                }
            }
        }
        if last != end {
            tokens.push(Token::text(diff(last, end)));
        }
        FastTokenizer { tokens, next: 0 }
    }
}

/// `lengthDiff`.
fn diff(from: Length, to: Length) -> Length {
    if lines_of(from) == lines_of(to) {
        to - from
    } else {
        to_length(lines_of(to) - lines_of(from), columns_of(to))
    }
}

impl TreeBrackets {
    fn token(&self, text: &str) -> Option<Token> {
        let (kind, node) = self.tokens.get(&text.to_lowercase())?;
        Some(Token {
            node: node.clone(),
            kind: Some(kind.clone()),
        })
    }

    /// The first bracket at or after `from` in `text`, as the regex finds it: its start and end, and its token,
    /// which is `None` when the configuration has capital letters the lower-cased match does not find. The direct
    /// scan answers when the bracket texts are ASCII, which every bundled language's are.
    fn find(&self, text: &[u16], from: usize) -> Option<(usize, usize, Option<Token>)> {
        if let Some(scan) = &self.scan {
            return scan.find(text, from).map(|(start, end, token)| {
                let token = token.map(|(kind, node)| Token {
                    node: node.clone(),
                    kind: Some(kind.clone()),
                });
                (start, end, token)
            });
        }
        let m = self.regex.as_ref()?.exec(text, from)?;
        let found = String::from_utf16_lossy(&text[m.start..m.end]);
        Some((m.start, m.end, self.token(&found)))
    }
}

impl Tokenizer for FastTokenizer {
    fn offset(&self) -> Length {
        0
    }

    fn read(&mut self) -> Result<Option<Token>, String> {
        let token = self.tokens.get(self.next).cloned();
        self.next += 1;
        Ok(token)
    }

    fn peek(&mut self) -> Result<Option<Token>, String> {
        Ok(self.tokens.get(self.next).cloned())
    }

    fn skip(&mut self, _length: Length) {}
}

/// A line with its tokens.
struct Line {
    text: Vec<u16>,
    tokens: Option<Rc<LineTokenList>>,
}

/// A token of a line, joined with those after it that look the same.
struct LineToken<'a> {
    end: i64,
    language: &'a str,
    has_brackets: bool,
}

impl Line {
    fn list(&self) -> Option<&LineTokenList> {
        self.tokens
            .as_deref()
            .filter(|l| !l.blank && !l.tokens.is_empty())
    }

    fn count(&self) -> usize {
        self.list().map_or(1, |l| l.tokens.len())
    }

    /// `findTokenIndexAtOffset`.
    fn index_at(&self, offset: i64) -> usize {
        let Some(list) = self.list() else {
            return 0;
        };
        let next = list.tokens[1..].partition_point(|t| t.offset as i64 <= offset);
        next.min(list.tokens.len() - 1)
    }

    /// The token at an index, which moves to the last one that looks the same.
    fn token<'a>(&'a self, index: &mut usize, model_language: &'a str) -> LineToken<'a> {
        let Some(list) = self.list() else {
            return LineToken {
                end: self.text.len() as i64,
                language: model_language,
                has_brackets: true,
            };
        };
        let look = |i: usize| {
            let t = &list.tokens[i];
            (t.language.as_str(), &t.token_type)
        };
        let (language, token_type) = look(*index);
        let meta = token_theme::metadata(token_type);
        while *index + 1 < list.tokens.len() {
            let next = look(*index + 1);
            let same = next.0 == language
                && (next.1 == token_type || token_theme::metadata(next.1) == meta);
            if !same {
                break;
            }
            *index += 1;
        }
        LineToken {
            end: list
                .tokens
                .get(*index + 1)
                .map_or(list.len, |next| next.offset) as i64,
            language,
            has_brackets: list.balanced_at(*index) && token_theme::metadata_standard_type(meta) == STD_OTHER,
        }
    }
}

/// `TextBufferTokenizer`: the brackets of the text in the tokens that are not strings, comments or regular
/// expressions, as the tokens are now.
struct TextTokenizer<'a> {
    model: &'a TextModel,
    reg: &'a Registry,
    offset: Length,
    peeked: Option<Option<Token>>,
    line_count: i64,
    last_line_length: i64,
    /// The reader's own position, which is after the peeked token.
    line: i64,
    column: i64,
    content: Option<Line>,
    token: usize,
    /// The bracket after the text that was read last.
    bracket: Option<Token>,
    /// The language support of the last token read, which most tokens share. Looking it up by name for every
    /// token of a large file is a hash of the language id each time.
    support: RefCell<Option<Rc<LanguageSupport>>>,
    /// The text buffer of a line the reader skipped past, for the next line it loads.
    spare_text: Vec<u16>,
}

impl<'a> TextTokenizer<'a> {
    fn new(model: &'a TextModel, reg: &'a Registry) -> TextTokenizer<'a> {
        let line_count = model.line_count();
        TextTokenizer {
            model,
            reg,
            offset: 0,
            peeked: None,
            line_count: line_count as i64,
            last_line_length: (model.line_max_column(line_count).unwrap_or(1) - 1) as i64,
            line: 0,
            column: 0,
            content: None,
            token: 0,
            bracket: None,
            support: RefCell::new(None),
            spare_text: Vec::new(),
        }
    }

    /// The line the reader is on, in a text buffer reused from the line before it.
    fn load(&self, mut text: Vec<u16>) -> Line {
        let line = self.line as usize;
        self.model.line_content_units_into(line + 1, &mut text);
        Line {
            text,
            tokens: self.model.tokens.current(line),
        }
    }

    fn support(&self, language: &str) -> Result<Rc<LanguageSupport>, String> {
        if let Some(support) = self.support.borrow().as_ref() {
            if support.id == language {
                return Ok(support.clone());
            }
        }
        let support = LanguageSupport::get(self.reg, language)?;
        *self.support.borrow_mut() = Some(support.clone());
        Ok(support)
    }

    fn end_of_text(&self) -> Length {
        to_length(self.line_count - 1, self.last_line_length)
    }

    /// The next bracket in a token, with the column where it starts.
    fn find_bracket(
        &self,
        text: &[u16],
        token: &LineToken,
    ) -> Result<Option<(i64, Token)>, String> {
        let end = token.end.min(text.len() as i64);
        if !token.has_brackets || self.column >= end {
            return Ok(None);
        }
        let support = self.support(token.language)?;
        if support.tree.regex.is_none() {
            return Ok(None);
        }
        // The pattern sees only the rest of the token, so a word can start at its start.
        let rest = &text[self.column as usize..end as usize];
        let Some((start, _, bracket)) = support.tree.find(rest, 0) else {
            return Ok(None);
        };
        Ok(bracket.map(|b| (self.column + start as i64, b)))
    }

    /// `NonPeekableTextBufferTokenizer.read`.
    fn read_next(&mut self) -> Result<Option<Token>, String> {
        if let Some(bracket) = self.bracket.take() {
            self.column += bracket.node.length;
            return Ok(Some(bracket));
        }
        let start = to_length(self.line, self.column);
        if start >= self.end_of_text() {
            return Ok(None);
        }
        let mut content = match self.content.take() {
            Some(content) => content,
            None => {
                let spare = std::mem::take(&mut self.spare_text);
                let content = self.load(spare);
                self.token = if self.column == 0 {
                    0
                } else {
                    content.index_at(self.column)
                };
                content
            }
        };
        // A text that is too long would make each edit in it slow.
        let mut work = 0;
        loop {
            if self.token < content.count() {
                let token = content.token(&mut self.token, self.model.language_id());
                let bracket = self.find_bracket(&content.text, &token)?;
                if let Some((column, bracket)) = bracket {
                    let is_first = to_length(self.line, column) == start;
                    self.column = column;
                    if is_first {
                        self.column += bracket.node.length;
                        self.content = Some(content);
                        return Ok(Some(bracket));
                    }
                    self.bracket = Some(bracket);
                    break;
                }
                work += token.end - self.column;
                self.column = token.end;
                self.token += 1;
            } else {
                if self.line == self.line_count - 1 {
                    break;
                }
                self.line += 1;
                self.column = 0;
                self.token = 0;
                content = self.load(std::mem::take(&mut content.text));
                work += 33;
                if work > 1000 {
                    break;
                }
            }
            if work > 1500 {
                break;
            }
        }
        self.content = Some(content);
        let end = to_length(self.line, self.column);
        if end <= start {
            // The tokens of the last line end before its text, as an edit has left them. Monaco reads the same empty
            // text for ever here, until it runs out of memory.
            self.column = self.last_line_length;
            return Ok(Some(Token::text(diff(start, self.end_of_text()))));
        }
        Ok(Some(Token::text(diff(start, end))))
    }
}

impl Tokenizer for TextTokenizer<'_> {
    fn offset(&self) -> Length {
        self.offset
    }

    fn read(&mut self) -> Result<Option<Token>, String> {
        let token = match self.peeked.take() {
            Some(token) => token,
            None => self.read_next()?,
        };
        if let Some(token) = &token {
            self.offset = add(self.offset, token.node.length);
        }
        Ok(token)
    }

    fn peek(&mut self) -> Result<Option<Token>, String> {
        if self.peeked.is_none() {
            self.peeked = Some(self.read_next()?);
        }
        Ok(self.peeked.clone().flatten())
    }

    fn skip(&mut self, length: Length) {
        self.peeked = None;
        self.bracket = None;
        self.offset = add(self.offset, length);
        let (line, column) = (lines_of(self.offset), columns_of(self.offset));
        if line != self.line {
            self.line = line;
            if let Some(content) = self.content.take() {
                self.spare_text = content.text;
            }
        }
        self.column = column;
        if let Some(content) = &self.content {
            self.token = if column == 0 {
                0
            } else {
                content.index_at(column)
            };
        }
    }
}

/// `Parser`.
struct Parser<T: Tokenizer> {
    tokenizer: T,
    old: Option<NodeReader>,
    mapper: PositionMapper,
}

fn parse<T: Tokenizer>(
    tokenizer: T,
    edits: &[TextEdit],
    old: Option<Rc<Node>>,
) -> Result<Rc<Node>, String> {
    let mut parser = Parser {
        tokenizer,
        old: old.map(NodeReader::new),
        mapper: PositionMapper::new(edits),
    };
    let tree = parser.list(&Ids::default(), 0)?;
    Ok(tree.unwrap_or_else(|| Node::leaf(0, NodeKind::List { height: 0 })))
}

impl<T: Tokenizer> Parser<T> {
    fn list(&mut self, opened: &Ids, level: usize) -> Result<Option<Rc<Node>>, String> {
        let mut items = Vec::new();
        loop {
            let child = match self.reuse(opened) {
                Some(child) => child,
                None => {
                    let Some(token) = self.tokenizer.peek()? else {
                        break;
                    };
                    let closes = |k: &Rc<Kind>| k.closing && k.ids.intersects(opened);
                    if token.kind.as_ref().is_some_and(closes) {
                        break;
                    }
                    self.child(opened, level + 1)?
                }
            };
            items.push(child);
        }
        Ok(if self.old.is_some() {
            concat_trees(items)
        } else {
            concat_same_height(items)
        })
    }

    /// `tryReadChildFromCache`.
    fn reuse(&mut self, opened: &Ids) -> Option<Rc<Node>> {
        let old = self.old.as_mut()?;
        let offset = self.tokenizer.offset();
        // An edit may make a bracket longer, so a node that touches an edit is not used again.
        let limit = self.mapper.distance_to_next_change(offset);
        if limit == Some(0) {
            return None;
        }
        let node = old.longest_at(self.mapper.before_change(offset), |node| {
            limit.is_none_or(|limit| node.length < limit) && node.can_be_reused(opened)
        })?;
        self.tokenizer.skip(node.length);
        Some(node)
    }

    fn child(&mut self, opened: &Ids, level: usize) -> Result<Rc<Node>, String> {
        let Some(token) = self.tokenizer.read()? else {
            return Err("the bracket parser read past the end".to_string());
        };
        let Some(kind) = token.kind else {
            return Ok(token.node);
        };
        if kind.closing {
            return Ok(Rc::new(Node {
                length: token.node.length,
                missing: kind.ids.clone(),
                kind: NodeKind::Unexpected,
                children: Default::default(),
            }));
        }
        if level > MAX_PARSE_LEVEL {
            return Ok(Node::leaf(token.node.length, NodeKind::Text));
        }
        let child = self.list(&opened.merge(&kind.ids), level + 1)?;
        let mut closing = None;
        if let Some(next) = self.tokenizer.peek()? {
            if let Some(k) = next.kind.filter(|k| k.closing) {
                if k.id == kind.id || k.ids.intersects(&kind.ids) {
                    self.tokenizer.read()?;
                    closing = Some((k, next.node));
                }
            }
        }
        Ok(Node::pair((kind, token.node), child, closing))
    }
}

/// `BracketPairsTree`: the trees of a model with the edits they have not seen.
#[derive(Clone, Debug)]
pub(crate) struct BracketPairsTree {
    /// `initialAstWithoutTokens`: the tree that is shown until the background tokenization completes, so that the
    /// colours do not flicker. New tokens do not change it.
    pub(crate) initial: Option<Rc<Node>>,
    with_tokens: Rc<Node>,
    edits_for_initial: Vec<TextEdit>,
    edits: Vec<TextEdit>,
}

impl BracketPairsTree {
    pub(crate) fn new(model: &TextModel, reg: &Registry) -> Result<BracketPairsTree, String> {
        let mut shows_initial = true;
        let tree = if !model.tokens.has_tokens() {
            let support = LanguageSupport::get(reg, model.language_id())?;
            parse(FastTokenizer::new(model, &support.tree), &[], None)?
        } else {
            shows_initial = !model.tokens.completed;
            parse(TextTokenizer::new(model, reg), &[], None)?
        };
        Ok(BracketPairsTree {
            initial: shows_initial.then(|| tree.clone()),
            with_tokens: tree,
            edits_for_initial: Vec::new(),
            edits: Vec::new(),
        })
    }

    /// `handleEdits`.
    pub(crate) fn queue(&mut self, edits: &[TextEdit], is_token_change: bool) {
        self.edits = combine_edits(&self.edits, edits);
        if self.initial.is_some() && !is_token_change {
            self.edits_for_initial = combine_edits(&self.edits_for_initial, edits);
        }
    }

    fn reparse(
        &self,
        model: &TextModel,
        reg: &Registry,
        edits: &[TextEdit],
        old: &Rc<Node>,
    ) -> Result<Rc<Node>, String> {
        parse(TextTokenizer::new(model, reg), edits, Some(old.clone()))
    }

    /// `flushQueue` for the tree that is shown. While the initial tree is shown, the edits queued for the tree
    /// with tokens stay queued: colours and bracket matching read the initial tree, and absorbing every batch of
    /// new tokens into the other tree on each decorations read rescans the tokenized region for a tree nobody
    /// looks at. Those edits are absorbed when the tokenization completes and the shown tree becomes the tree
    /// with tokens, or when a query asks for that tree itself (`flush_with_tokens`).
    pub(crate) fn flush_shown(&mut self, model: &TextModel, reg: &Registry) -> Result<(), String> {
        if self.initial.is_some() {
            if !self.edits_for_initial.is_empty() {
                let initial = self.initial.as_ref().expect("the initial tree is shown");
                let reparsed = self.reparse(model, reg, &self.edits_for_initial, initial)?;
                self.initial = Some(reparsed);
                self.edits_for_initial.clear();
            }
        } else {
            self.edits_for_initial.clear();
            self.flush_with_tokens(model, reg)?;
        }
        Ok(())
    }

    /// `flushQueue` for the tree with tokens, for a query that reads it rather than the tree that is shown.
    pub(crate) fn flush_with_tokens(
        &mut self,
        model: &TextModel,
        reg: &Registry,
    ) -> Result<(), String> {
        if !self.edits.is_empty() {
            let reparsed = self.reparse(model, reg, &self.edits, &self.with_tokens)?;
            self.with_tokens = reparsed;
            self.edits.clear();
        }
        Ok(())
    }

    /// The initial tree is shown no longer: the tree with tokens is the shown tree from now on. Answers whether
    /// the initial tree was shown.
    pub(crate) fn show_with_tokens(&mut self) -> bool {
        self.edits_for_initial.clear();
        self.initial.take().is_some()
    }

    /// The tree that is shown.
    pub(crate) fn shown(&self) -> &Rc<Node> {
        self.initial.as_ref().unwrap_or(&self.with_tokens)
    }

    pub(crate) fn with_tokens(&self) -> &Rc<Node> {
        &self.with_tokens
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Edit;
    use crate::monarch::bundled_registry;

    fn describe(node: &Node, start: Length, out: &mut Vec<String>) {
        let mut at = start;
        match &node.kind {
            NodeKind::Text | NodeKind::Bracket => {}
            NodeKind::Unexpected => out.push(format!("{:?}", range_between(start, add(start, 1)))),
            NodeKind::Pair { closing, .. } => out.push(format!(
                "{:?} {}",
                range_between(start, add(start, node.length)),
                closing.is_some()
            )),
            NodeKind::List { height } => {
                assert!(node.children().all(|c| c.height() + 1 == *height));
            }
        }
        for child in node.children() {
            describe(child, at, out);
            at = add(at, child.length);
        }
        assert!(node.children().next().is_none() || at == add(start, node.length));
    }

    fn pairs(tree: &Node) -> Vec<String> {
        let mut out = Vec::new();
        describe(tree, 0, &mut out);
        out
    }

    /// With all tokens in place, the tree that is made from the old one has the pairs of a new one.
    #[test]
    fn edits_give_the_pairs_of_a_new_tree() {
        let reg = bundled_registry();
        let pieces = [
            "(", ")", "{", "}", "[", "]", "\n", "a", "\"", " ", "/* (", "*/", "{\n}",
        ];
        let mut seed = 7u64;
        let mut random = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut model = TextModel::new("f(a[1], {\n  b: [(c)],\n});\n");
        model.set_language_id("javascript");
        model.assume_background_complete();
        model.request_brackets();
        model.bracket_pairs(&reg).unwrap();
        for step in 0..600 {
            for _ in 0..=random(3) {
                let length = model.length();
                let start = random(length + 1);
                let end = (start + random(4)).min(length);
                let range = Range::new(model.position_at(start), model.position_at(end));
                let text: String = (0..random(5))
                    .map(|_| pieces[random(pieces.len())])
                    .collect();
                let edit = Edit::new(range, &text);
                model.apply_edits(&[edit], false, &[]).unwrap();
            }
            model.assume_background_complete();
            let got = model
                .bracket_pairs(&reg)
                .unwrap()
                .unwrap()
                .with_tokens()
                .clone();
            let fresh = parse(TextTokenizer::new(&model, &reg), &[], None).unwrap();
            assert_eq!(got.length, fresh.length, "step {step}");
            assert_eq!(pairs(&got), pairs(&fresh), "step {step}");
        }
    }

    /// While the initial tree is shown, reading it leaves the edits of the tree with tokens queued; only a query
    /// for that tree absorbs them.
    #[test]
    fn the_shown_tree_does_not_flush_the_tree_with_tokens() {
        let reg = bundled_registry();
        let mut model = TextModel::new(&"f(a);\n".repeat(20));
        model.set_language_id("javascript");
        model.tokenize_live();
        model.request_brackets();
        let tree = model.bracket_pairs(&reg).unwrap().unwrap();
        assert!(tree.initial.is_some() && tree.edits.is_empty());

        // New tokens queue edits for the tree with tokens alone.
        model.force_tokenization(&reg, 5).unwrap();
        let tree = model.bracket_pairs(&reg).unwrap().unwrap();
        assert!(!tree.edits.is_empty() && tree.edits_for_initial.is_empty());

        // A text edit queues for both; reading the shown tree absorbs only its own.
        let at = Position::new(1, 1);
        model
            .apply_edits(&[Edit::new(Range::new(at, at), "(")], false, &[])
            .unwrap();
        let tree = model.bracket_pairs(&reg).unwrap().unwrap();
        assert!(!tree.edits.is_empty() && tree.edits_for_initial.is_empty());

        let tree = model.bracket_pairs_with_tokens(&reg).unwrap().unwrap();
        assert!(tree.edits.is_empty());
    }

    #[test]
    fn two_groups_of_edits_combine() {
        let edit = |start, end, new_length| TextEdit {
            start,
            end,
            new_length,
        };
        // "abcdef": `b` becomes `xyz`, and then `yzc` goes.
        let both = combine_edits(&[edit(1, 2, 3)], &[edit(2, 5, 0)]);
        assert_eq!(both, [edit(1, 3, 1)]);
        let apart = combine_edits(&[edit(1, 2, 3)], &[edit(6, 7, 1)]);
        assert_eq!(apart, [edit(1, 2, 3), edit(4, 5, 1)]);
    }
}
