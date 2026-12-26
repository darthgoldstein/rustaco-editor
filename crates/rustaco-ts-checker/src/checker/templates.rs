//! Template literal types and the string mappings (`Uppercase` and the others): what they match and
//! what inference takes from them.

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::{number_to_string, parse_pseudo_big_int, string_to_number, Scanner};

use super::data::*;
use super::Checker;
use crate::generated::flags::type_flags as tf;

/// `+text`, the number a string converts to.
fn number_of(text: &[u16]) -> f64 {
    let whitespace = |c: u16| char::from_u32(u32::from(c)).is_some_and(|c| c.is_whitespace() || c == '\u{feff}');
    let Some(start) = text.iter().position(|&c| !whitespace(c)) else { return 0.0 };
    let end = text.iter().rposition(|&c| !whitespace(c)).map_or(0, |i| i + 1);
    string_to_number(&text[start..end])
}

/// The number `text` spells, where it spells one; with `round_trip`, only as `"" + n` writes it.
fn valid_number(text: &[u16], round_trip: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    let value = number_of(text);
    value.is_finite() && (!round_trip || number_to_string(value) == text)
}

fn find(text: &[u16], delimiter: &[u16], from: usize) -> Option<usize> {
    if from > text.len() {
        return None;
    }
    text[from..].windows(delimiter.len()).position(|w| w == delimiter).map(|i| i + from)
}

/// `toUpperCase` and `toLowerCase`, which leave lone surrogates as they are.
fn change_case(text: &[u16], upper: bool) -> Vec<u16> {
    let mut out = Vec::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut Vec<u16>| {
        if !run.is_empty() {
            let changed = if upper { run.to_uppercase() } else { run.to_lowercase() };
            out.extend(changed.encode_utf16());
            run.clear();
        }
    };
    for unit in char::decode_utf16(text.iter().copied()) {
        match unit {
            Ok(c) => run.push(c),
            Err(lone) => {
                flush(&mut run, &mut out);
                out.push(lone.unpaired_surrogate());
            }
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The first character with its case changed.
fn change_first(text: &[u16], upper: bool) -> Vec<u16> {
    // `charAt(0)` is one code unit, so a surrogate pair is left as it is.
    if text.is_empty() {
        return Vec::new();
    }
    let mut out = if (0xD800..=0xDFFF).contains(&text[0]) { vec![text[0]] } else { change_case(&text[..1], upper) };
    out.extend_from_slice(&text[1..]);
    out
}

impl<'p> Checker<'p> {
    pub(crate) fn string_mapping_operand(&self, t: TypeId) -> TypeId {
        match self.ty(t).data {
            TypeData::StringMapping { type_ } => type_,
            _ => t,
        }
    }

    fn mapping_name(&self, symbol: SymbolId) -> String {
        String::from_utf16_lossy(self.atoms.get(self.symbol(symbol).name))
    }

    fn apply_string_mapping(&self, symbol: SymbolId, text: &[u16]) -> Vec<u16> {
        match self.mapping_name(symbol).as_str() {
            "Uppercase" => change_case(text, true),
            "Lowercase" => change_case(text, false),
            "Capitalize" => change_first(text, true),
            "Uncapitalize" => change_first(text, false),
            _ => text.to_vec(),
        }
    }

    pub(crate) fn get_string_mapping_type(&mut self, symbol: SymbolId, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if flags & (tf::UNION | tf::NEVER) != 0 {
            return self.map_type(t, |c, t| c.get_string_mapping_type(symbol, t));
        }
        if flags & tf::STRING_LITERAL != 0 {
            let Some(&LiteralValue::String(value)) = self.literal_value(t) else { return t };
            let text = self.atoms.get(value).to_vec();
            let mapped = self.apply_string_mapping(symbol, &text);
            let atom = self.atoms.intern(&mapped);
            return self.get_string_literal_type(atom);
        }
        if flags & tf::TEMPLATE_LITERAL != 0 {
            let TypeData::TemplateLiteral { texts, types } = &self.ty(t).data else { return t };
            let (mut texts, mut types) = (texts.to_vec(), types.to_vec());
            match self.mapping_name(symbol).as_str() {
                name @ ("Uppercase" | "Lowercase") => {
                    for text in &mut texts {
                        let changed = change_case(self.atoms.get(*text), name == "Uppercase");
                        *text = self.atoms.intern(&changed);
                    }
                    for t in &mut types {
                        *t = self.get_string_mapping_type(symbol, *t);
                    }
                }
                name @ ("Capitalize" | "Uncapitalize") => {
                    if self.atoms.get(texts[0]).is_empty() {
                        types[0] = self.get_string_mapping_type(symbol, types[0]);
                    } else {
                        let changed = change_first(self.atoms.get(texts[0]), name == "Capitalize");
                        texts[0] = self.atoms.intern(&changed);
                    }
                }
                _ => {}
            }
            return self.get_template_literal_type(&texts, &types);
        }
        // `Mapping<Mapping<T>>` is `Mapping<T>`.
        if flags & tf::STRING_MAPPING != 0 && symbol == self.ty(t).symbol {
            return t;
        }
        if flags & (tf::ANY | tf::STRING | tf::STRING_MAPPING) != 0 || self.is_generic_index_type(t) {
            return self.generic_string_mapping_type(symbol, t);
        }
        // `Mapping<`${number}`>` and `Mapping<`${bigint}`>`.
        if self.is_pattern_literal_placeholder_type(t) {
            let empty = self.atoms.intern(&[]);
            let template = self.get_template_literal_type(&[empty, empty], &[t]);
            return self.generic_string_mapping_type(symbol, template);
        }
        t
    }

    fn generic_string_mapping_type(&mut self, symbol: SymbolId, t: TypeId) -> TypeId {
        if let Some(&known) = self.string_mapping_types.get(&(symbol, t)) {
            return known;
        }
        let result = self.create_type(tf::STRING_MAPPING);
        self.ty_mut(result).symbol = symbol;
        self.ty_mut(result).data = TypeData::StringMapping { type_: t };
        self.string_mapping_types.insert((symbol, t), result);
        result
    }

    pub(crate) fn is_type_matched_by_template_literal_or_string_mapping(&mut self, source: TypeId, template: TypeId) -> bool {
        if self.flags(template) & tf::TEMPLATE_LITERAL != 0 {
            self.is_type_matched_by_template_literal_type(source, template)
        } else {
            self.is_member_of_string_mapping(source, template)
        }
    }

    pub(crate) fn template_literals_definitely_unrelated(&mut self, source: TypeId, target: TypeId) -> bool {
        let (TypeData::TemplateLiteral { texts: s, .. }, TypeData::TemplateLiteral { texts: t, .. }) =
            (&self.ty(source).data, &self.ty(target).data)
        else {
            return false;
        };
        let (source_start, target_start) = (self.atoms.get(s[0]), self.atoms.get(t[0]));
        let (source_end, target_end) = (self.atoms.get(s[s.len() - 1]), self.atoms.get(t[t.len() - 1]));
        let start = source_start.len().min(target_start.len());
        let end = source_end.len().min(target_end.len());
        source_start[..start] != target_start[..start]
            || source_end[source_end.len() - end..] != target_end[target_end.len() - end..]
    }

    pub(crate) fn is_type_matched_by_template_literal_type(&mut self, source: TypeId, target: TypeId) -> bool {
        let Some(inferences) = self.infer_types_from_template_literal_type(source, target) else { return false };
        let TypeData::TemplateLiteral { types, .. } = &self.ty(target).data else { return false };
        let types = types.clone();
        inferences.iter().enumerate().all(|(i, &r)| self.is_valid_type_for_placeholder(r, types[i]))
    }

    pub(crate) fn infer_types_from_template_literal_type(&mut self, source: TypeId, target: TypeId) -> Option<Vec<TypeId>> {
        if self.flags(source) & tf::STRING_LITERAL != 0 {
            let Some(&LiteralValue::String(value)) = self.literal_value(source) else { return None };
            return self.infer_from_literal_parts(&[value], &[], target);
        }
        if self.flags(source) & tf::TEMPLATE_LITERAL == 0 {
            return None;
        }
        let TypeData::TemplateLiteral { texts, types } = &self.ty(source).data else { return None };
        let (source_texts, source_types) = (texts.clone(), types.clone());
        let TypeData::TemplateLiteral { texts, types } = &self.ty(target).data else { return None };
        let (target_texts, target_types) = (texts.clone(), types.clone());
        if source_texts != target_texts {
            return self.infer_from_literal_parts(&source_texts, &source_types, target);
        }
        let mut result = Vec::new();
        for (i, &s) in source_types.iter().enumerate() {
            let from = self.get_base_constraint_or_type(s);
            let to = self.get_base_constraint_or_type(target_types[i]);
            result.push(if self.is_type_assignable_to(from, to) { s } else { self.string_like_type_for_type(s) });
        }
        Some(result)
    }

    fn string_like_type_for_type(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & (tf::ANY | tf::STRING_LIKE) != 0 {
            return t;
        }
        let empty = self.atoms.intern(&[]);
        self.get_template_literal_type(&[empty, empty], &[t])
    }

    fn infer_from_literal_parts(&mut self, source_texts: &[Atom], source_types: &[TypeId], target: TypeId) -> Option<Vec<TypeId>> {
        let TypeData::TemplateLiteral { texts, .. } = &self.ty(target).data else { return None };
        let target_texts: Vec<Vec<u16>> = texts.iter().map(|&t| self.atoms.get(t).to_vec()).collect();
        let sources: Vec<Vec<u16>> = source_texts.iter().map(|&t| self.atoms.get(t).to_vec()).collect();
        let last_source = sources.len() - 1;
        let start_text = &sources[0];
        let end_text = &sources[last_source];
        let last_target = target_texts.len() - 1;
        let target_start = &target_texts[0];
        let target_end = &target_texts[last_target];
        if last_source == 0 && start_text.len() < target_start.len() + target_end.len()
            || !start_text.starts_with(target_start)
            || !end_text.ends_with(target_end)
        {
            return None;
        }
        let remaining_end = end_text[..end_text.len() - target_end.len()].to_vec();
        let source_text = |i: usize| if i < last_source { &sources[i] } else { &remaining_end };
        // Where each match ends: the source segment and the position in it.
        let mut ends = Vec::new();
        let mut segment = 0;
        let mut position = target_start.len();
        for delimiter in target_texts.iter().take(last_target).skip(1) {
            if !delimiter.is_empty() {
                let mut s = segment;
                let mut p = position;
                loop {
                    if let Some(found) = find(source_text(s), delimiter, p) {
                        p = found;
                        break;
                    }
                    s += 1;
                    if s == sources.len() {
                        return None;
                    }
                    p = 0;
                }
                ends.push((s, p));
                segment = s;
                position = p + delimiter.len();
            } else if position < source_text(segment).len() {
                ends.push((segment, position + 1));
                position += 1;
            } else if segment < last_source {
                ends.push((segment + 1, 0));
                segment += 1;
                position = 0;
            } else {
                return None;
            }
        }
        ends.push((last_source, source_text(last_source).len()));
        let mut matches = Vec::new();
        let mut segment = 0;
        let mut position = target_start.len();
        for (i, &(s, p)) in ends.iter().enumerate() {
            let matched = if s == segment {
                let text = source_text(s)[position.min(p)..p].to_vec();
                let atom = self.atoms.intern(&text);
                self.get_string_literal_type(atom)
            } else {
                let mut texts = vec![self.atoms.intern(&sources[segment][position..])];
                texts.extend_from_slice(&source_texts[segment + 1..s]);
                texts.push(self.atoms.intern(&source_text(s)[..p]));
                self.get_template_literal_type(&texts, &source_types[segment..s])
            };
            matches.push(matched);
            segment = s;
            position = p;
            if i + 1 < ends.len() {
                position += target_texts[i + 1].len();
            }
        }
        Some(matches)
    }

    fn is_valid_type_for_placeholder(&mut self, source: TypeId, target: TypeId) -> bool {
        if self.flags(target) & tf::INTERSECTION != 0 {
            let empty = self.intrinsics.empty_type_literal;
            return self
                .types_of(target)
                .into_iter()
                .all(|t| t == empty || self.is_valid_type_for_placeholder(source, t));
        }
        if self.flags(target) & tf::STRING != 0 || self.is_type_assignable_to(source, target) {
            return true;
        }
        if self.flags(source) & tf::STRING_LITERAL != 0 {
            let Some(&LiteralValue::String(value)) = self.literal_value(source) else { return false };
            let value = self.atoms.get(value).to_vec();
            let flags = self.flags(target);
            return flags & tf::NUMBER != 0 && valid_number(&value, false)
                || flags & tf::BIG_INT != 0 && self.valid_big_int(&value, false)
                || flags & (tf::BOOLEAN_LITERAL | tf::NULLABLE) != 0
                    && value == self.intrinsic_name(target).encode_utf16().collect::<Vec<_>>()
                || flags & tf::STRING_MAPPING != 0 && self.is_member_of_string_mapping(source, target)
                || flags & tf::TEMPLATE_LITERAL != 0 && self.is_type_matched_by_template_literal_type(source, target);
        }
        if self.flags(source) & tf::TEMPLATE_LITERAL != 0 {
            let TypeData::TemplateLiteral { texts, types } = &self.ty(source).data else { return false };
            let (texts, types) = (texts.clone(), types.clone());
            return texts.len() == 2
                && self.atoms.get(texts[0]).is_empty()
                && self.atoms.get(texts[1]).is_empty()
                && self.is_type_assignable_to(types[0], target);
        }
        false
    }

    pub(crate) fn is_member_of_string_mapping(&mut self, source: TypeId, target: TypeId) -> bool {
        let flags = self.flags(target);
        if flags & tf::ANY != 0 {
            return true;
        }
        if flags & (tf::STRING | tf::TEMPLATE_LITERAL) != 0 {
            return self.is_type_assignable_to(source, target);
        }
        if flags & tf::STRING_MAPPING != 0 {
            let mut mappings = Vec::new();
            let mut inner = target;
            while self.flags(inner) & tf::STRING_MAPPING != 0 {
                mappings.insert(0, self.ty(inner).symbol);
                inner = self.string_mapping_operand(inner);
            }
            let mut mapped = source;
            for symbol in mappings {
                mapped = self.get_string_mapping_type(symbol, mapped);
            }
            return mapped == source && self.is_member_of_string_mapping(source, inner);
        }
        false
    }

    /// Whether `text` spells a `bigint`.
    fn valid_big_int(&mut self, text: &[u16], round_trip: bool) -> bool {
        if text.is_empty() {
            return false;
        }
        let mut source = text.to_vec();
        source.push(u16::from(b'n'));
        let mut scanner = Scanner::new(&source, 99, false);
        scanner.skip_trivia = false;
        let mut token = scanner.scan();
        let negative = token == k::MINUS_TOKEN;
        if negative {
            token = scanner.scan();
        }
        scanner.errors.is_empty()
            && token == k::BIG_INT_LITERAL
            && scanner.pos == text.len() + 1
            && scanner.token_flags & rustaco_ts_syntax::scanner::CONTAINS_SEPARATOR == 0
            && (!round_trip || {
                let digits = parse_pseudo_big_int(&scanner.token_value);
                let written = if negative && digits != "0" { format!("-{digits}") } else { digits };
                written.encode_utf16().collect::<Vec<_>>() == text
            })
    }

    fn big_int_literal_from(&mut self, text: &[u16]) -> TypeId {
        let negative = text.first() == Some(&u16::from(b'-'));
        let mut source = text[usize::from(negative)..].to_vec();
        source.push(u16::from(b'n'));
        let digits = parse_pseudo_big_int(&source);
        let negative = negative && digits != "0";
        let digits: Vec<u16> = digits.encode_utf16().collect();
        let atom = self.atoms.intern(&digits);
        self.get_big_int_literal_type(negative, atom)
    }

    /// The type a matched string stands for under a placeholder's constraint, as inference
    /// prefers it.
    pub(crate) fn literal_matching_constraint(&mut self, source: TypeId, constraint: TypeId) -> Option<TypeId> {
        let constraint_types = if self.flags(constraint) & tf::UNION != 0 { self.types_of(constraint) } else { vec![constraint] };
        let mut all = 0;
        for &t in &constraint_types {
            all |= self.flags(t);
        }
        if all & tf::STRING != 0 {
            return None;
        }
        let Some(&LiteralValue::String(value)) = self.literal_value(source) else { return None };
        let text = self.atoms.get(value).to_vec();
        if all & tf::NUMBER_LIKE != 0 && !valid_number(&text, true) {
            all &= !tf::NUMBER_LIKE;
        }
        if all & tf::BIG_INT_LIKE != 0 && !self.valid_big_int(&text, true) {
            all &= !tf::BIG_INT_LIKE;
        }
        let mut matching = self.intrinsics.never;
        for right in constraint_types {
            if self.flags(right) & all == 0 {
                continue;
            }
            let (left, flags) = (self.flags(matching), self.flags(right));
            matching = if left & tf::STRING != 0 {
                matching
            } else if flags & tf::STRING != 0 {
                source
            } else if left & tf::TEMPLATE_LITERAL != 0 {
                matching
            } else if flags & tf::TEMPLATE_LITERAL != 0 && self.is_type_matched_by_template_literal_type(source, right) {
                source
            } else if left & tf::STRING_MAPPING != 0 {
                matching
            } else if flags & tf::STRING_MAPPING != 0 && {
                let symbol = self.ty(right).symbol;
                self.apply_string_mapping(symbol, &text) == text
            } {
                source
            } else if left & tf::STRING_LITERAL != 0 {
                matching
            } else if flags & tf::STRING_LITERAL != 0 && matches!(self.literal_value(right), Some(&LiteralValue::String(v)) if v == value)
            {
                right
            } else if left & tf::NUMBER != 0 {
                matching
            } else if flags & tf::NUMBER != 0 {
                self.get_number_literal_type(number_of(&text))
            } else if left & tf::ENUM != 0 {
                matching
            } else if flags & tf::ENUM != 0 {
                self.get_number_literal_type(number_of(&text))
            } else if left & tf::NUMBER_LITERAL != 0 {
                matching
            } else if flags & tf::NUMBER_LITERAL != 0
                && matches!(self.literal_value(right), Some(&LiteralValue::Number(v)) if v == number_of(&text))
            {
                right
            } else if left & tf::BIG_INT != 0 {
                matching
            } else if flags & tf::BIG_INT != 0 {
                self.big_int_literal_from(&text)
            } else if left & tf::BIG_INT_LITERAL != 0 {
                matching
            } else if flags & tf::BIG_INT_LITERAL != 0 && self.template_string_for_type(right) == text {
                right
            } else if left & tf::BOOLEAN != 0 {
                matching
            } else if flags & tf::BOOLEAN != 0 {
                match String::from_utf16_lossy(&text).as_str() {
                    "true" => self.intrinsics.true_,
                    "false" => self.intrinsics.false_,
                    _ => self.intrinsics.boolean,
                }
            } else if left & tf::BOOLEAN_LITERAL != 0 {
                matching
            } else if flags & tf::BOOLEAN_LITERAL != 0 && self.intrinsic_name(right).encode_utf16().eq(text.iter().copied()) {
                right
            } else if left & tf::UNDEFINED != 0 {
                matching
            } else if flags & tf::UNDEFINED != 0 && self.intrinsic_name(right).encode_utf16().eq(text.iter().copied()) {
                right
            } else if left & tf::NULL != 0 {
                matching
            } else if flags & tf::NULL != 0 && self.intrinsic_name(right).encode_utf16().eq(text.iter().copied()) {
                right
            } else {
                matching
            };
        }
        (self.flags(matching) & tf::NEVER == 0).then_some(matching)
    }
}
