//! `reScanSlashToken` with `reportErrors` and `scanRegularExpressionWorker`: the errors inside a
//! regular expression literal, which the checker reports as grammar errors. Annex B is on, as
//! TypeScript has it.

use std::collections::HashSet;

use super::*;
use crate::chars::{char_size, code_point_at, is_ascii_letter, is_identifier_part, is_word_character};
use crate::diagnostics as d;
use crate::generated::regex as tables;
use crate::spelling::{spelling_suggestion, SpellingSearch};

mod flag {
    pub const HAS_INDICES: u32 = 1;
    pub const GLOBAL: u32 = 2;
    pub const IGNORE_CASE: u32 = 4;
    pub const MULTILINE: u32 = 8;
    pub const DOT_ALL: u32 = 16;
    pub const UNICODE: u32 = 32;
    pub const UNICODE_SETS: u32 = 64;
    pub const STICKY: u32 = 128;
    pub const ANY_UNICODE: u32 = UNICODE | UNICODE_SETS;
    pub const MODIFIERS: u32 = IGNORE_CASE | MULTILINE | DOT_ALL;
}

fn flag_of(ch: i32) -> Option<u32> {
    Some(match u8::try_from(ch).ok()? {
        b'd' => flag::HAS_INDICES,
        b'g' => flag::GLOBAL,
        b'i' => flag::IGNORE_CASE,
        b'm' => flag::MULTILINE,
        b's' => flag::DOT_ALL,
        b'u' => flag::UNICODE,
        b'v' => flag::UNICODE_SETS,
        b'y' => flag::STICKY,
        _ => return None,
    })
}

/// The errors in the regular expression literal between `pos` and `end`, its leading trivia
/// included.
pub fn check_regular_expression_literal(text: &[u16], language_version: u32, jsx_variant: bool, pos: usize, end: usize) -> Vec<ScanError> {
    let mut scanner = Scanner::new(text, language_version, jsx_variant);
    scanner.pos = pos;
    scanner.end = end.min(text.len());
    scanner.scan();
    scanner.errors.clear();
    scanner.report_regular_expression_errors();
    scanner.errors
}

/// The kind of a `--` or `&&` chain in a `v` mode character class.
#[derive(Clone, Copy, PartialEq)]
enum SetOperator {
    Intersection,
    Subtraction,
}

struct Worker<'s, 'a> {
    s: &'s mut Scanner<'a>,
    unicode_sets_mode: bool,
    any_unicode_mode: bool,
    named_capture_groups: bool,
    may_contain_strings: bool,
    number_of_capturing_groups: u32,
    /// In the order declared, which spelling suggestions try them in.
    group_specifiers: Vec<Vec<u16>>,
    group_name_references: Vec<(usize, usize, Vec<u16>)>,
    decimal_escapes: Vec<(usize, usize, f64)>,
    scope_stack: Vec<HashSet<Vec<u16>>>,
    top_scope: HashSet<Vec<u16>>,
}

const fn c(ch: u8) -> i32 {
    ch as i32
}

impl<'a> Scanner<'a> {
    fn report_regular_expression_errors(&mut self) {
        if self.token != k::SLASH_TOKEN && self.token != k::SLASH_EQUALS_TOKEN {
            return;
        }
        let start_of_body = self.token_start + 1;
        self.pos = start_of_body;
        let mut in_escape = false;
        let mut in_character_class = false;
        let mut named_capture_groups = false;
        loop {
            let ch = self.checked(self.pos);
            if ch == -1 || is_line_break(ch) {
                // The parser reports an unterminated literal.
                return;
            }
            if in_escape {
                in_escape = false;
            } else if ch == c(b'/') && !in_character_class {
                break;
            } else if ch == c(b'[') {
                in_character_class = true;
            } else if ch == c(b'\\') {
                in_escape = true;
            } else if ch == c(b']') {
                in_character_class = false;
            } else if !in_character_class
                && ch == c(b'(')
                && self.checked(self.pos + 1) == c(b'?')
                && self.checked(self.pos + 2) == c(b'<')
                && self.checked(self.pos + 3) != c(b'=')
                && self.checked(self.pos + 3) != c(b'!')
            {
                named_capture_groups = true;
            }
            self.pos += 1;
        }
        let end_of_body = self.pos;
        self.pos += 1;
        let mut flags = 0;
        loop {
            let ch = if self.pos < self.end { code_point_at(self.text, self.pos) } else { -1 };
            if ch == -1 || !is_identifier_part(ch, self.language_version) {
                break;
            }
            let size = char_size(ch);
            match flag_of(ch) {
                None => self.error_at(d::Unknown_regular_expression_flag, self.pos, size),
                Some(f) if flags & f != 0 => self.error_at(d::Duplicate_regular_expression_flag, self.pos, size),
                Some(f) if (flags | f) & flag::ANY_UNICODE == flag::ANY_UNICODE => {
                    self.error_at(d::The_Unicode_u_flag_and_the_Unicode_Sets_v_flag_cannot_be_set_simultaneously, self.pos, size)
                }
                Some(f) => {
                    flags |= f;
                    self.check_flag_availability(f, size);
                }
            }
            self.pos += size;
        }
        let saved_end = self.end;
        self.pos = start_of_body;
        self.end = end_of_body;
        Worker {
            unicode_sets_mode: flags & flag::UNICODE_SETS != 0,
            any_unicode_mode: flags & flag::ANY_UNICODE != 0,
            named_capture_groups,
            may_contain_strings: false,
            number_of_capturing_groups: 0,
            group_specifiers: Vec::new(),
            group_name_references: Vec::new(),
            decimal_escapes: Vec::new(),
            scope_stack: Vec::new(),
            top_scope: HashSet::new(),
            s: self,
        }
        .run();
        self.end = saved_end;
    }

    fn check_flag_availability(&mut self, f: u32, size: usize) {
        let (from, name) = match f {
            flag::HAS_INDICES => (9, "es2022"),
            flag::DOT_ALL => (5, "es2018"),
            flag::UNICODE | flag::STICKY => (2, "es6"),
            flag::UNICODE_SETS => (11, "es2024"),
            _ => return,
        };
        if self.language_version < from {
            self.error_arg(d::This_regular_expression_flag_is_only_available_when_targeting_0_or_later, self.pos, size, name);
        }
    }
}

impl Worker<'_, '_> {
    fn ch(&self) -> i32 {
        self.s.checked(self.s.pos)
    }

    fn at(&self, offset: usize) -> i32 {
        self.s.checked(self.s.pos + offset)
    }

    fn error(&mut self, message: Message, pos: usize, length: usize) {
        self.s.error_at(message, pos, length);
    }

    fn error_arg(&mut self, message: Message, pos: usize, length: usize, arg: &[u16]) {
        self.s.errors.push(ScanError { pos, length, message, arg: Some(arg.to_vec()) });
    }

    fn unexpected(&mut self, pos: usize, ch: i32) {
        self.error_arg(d::Unexpected_0_Did_you_mean_to_escape_it_with_backslash, pos, 1, &[ch as u16]);
    }

    fn run(mut self) {
        self.scan_disjunction(false);
        for (pos, end, name) in std::mem::take(&mut self.group_name_references) {
            if self.group_specifiers.contains(&name) {
                continue;
            }
            self.error_arg(d::There_is_no_capturing_group_named_0_in_this_regular_expression, pos, end - pos, &name);
            let mut search = SpellingSearch::new(&name);
            let mut suggestion = None;
            for candidate in &self.group_specifiers {
                if search.is_closer(candidate) {
                    suggestion = Some(candidate.clone());
                }
            }
            if let Some(suggestion) = suggestion {
                self.error_arg(d::Did_you_mean_0, pos, end - pos, &suggestion);
            }
        }
        for (pos, end, value) in std::mem::take(&mut self.decimal_escapes) {
            if value > f64::from(self.number_of_capturing_groups) {
                if self.number_of_capturing_groups != 0 {
                    let count = crate::utf16(&self.number_of_capturing_groups.to_string());
                    self.error_arg(
                        d::This_backreference_refers_to_a_group_that_does_not_exist_There_are_only_0_capturing_groups_in_this_regular_expression,
                        pos,
                        end - pos,
                        &count,
                    );
                } else {
                    self.error(
                        d::This_backreference_refers_to_a_group_that_does_not_exist_There_are_no_capturing_groups_in_this_regular_expression,
                        pos,
                        end - pos,
                    );
                }
            }
        }
    }

    fn scan_disjunction(&mut self, is_in_group: bool) {
        loop {
            self.scope_stack.push(std::mem::take(&mut self.top_scope));
            self.scan_alternative(is_in_group);
            self.top_scope = self.scope_stack.pop().unwrap_or_default();
            if self.ch() != c(b'|') {
                return;
            }
            self.s.pos += 1;
        }
    }

    fn scan_alternative(&mut self, is_in_group: bool) {
        let mut quantifiable = false;
        loop {
            let start = self.s.pos;
            let ch = self.ch();
            match ch {
                -1 => return,
                _ if ch == c(b'^') || ch == c(b'$') => {
                    self.s.pos += 1;
                    quantifiable = false;
                }
                _ if ch == c(b'\\') => {
                    self.s.pos += 1;
                    if self.ch() == c(b'b') || self.ch() == c(b'B') {
                        self.s.pos += 1;
                        quantifiable = false;
                    } else {
                        self.scan_atom_escape();
                        quantifiable = true;
                    }
                }
                _ if ch == c(b'(') => {
                    self.s.pos += 1;
                    quantifiable = self.scan_group_head();
                    self.scan_disjunction(true);
                    self.scan_expected_char(b')');
                }
                _ if ch == c(b'{') => {
                    self.s.pos += 1;
                    let digits_start = self.s.pos;
                    let min = self.scan_digits();
                    if !self.any_unicode_mode && min.is_empty() {
                        quantifiable = true;
                        continue;
                    }
                    if self.ch() == c(b',') {
                        self.s.pos += 1;
                        let max = self.scan_digits();
                        if min.is_empty() {
                            if !max.is_empty() || self.ch() == c(b'}') {
                                self.error(d::Incomplete_quantifier_Digit_expected, digits_start, 0);
                            } else {
                                self.unexpected(start, ch);
                                quantifiable = true;
                                continue;
                            }
                        } else if !max.is_empty()
                            && parse_int(&min, 10) > parse_int(&max, 10)
                            && (self.any_unicode_mode || self.ch() == c(b'}'))
                        {
                            self.error(d::Numbers_out_of_order_in_quantifier, digits_start, self.s.pos - digits_start);
                        }
                    } else if min.is_empty() {
                        if self.any_unicode_mode {
                            self.unexpected(start, ch);
                        }
                        quantifiable = true;
                        continue;
                    }
                    if self.ch() != c(b'}') {
                        if self.any_unicode_mode {
                            let pos = self.s.pos;
                            self.error_arg(d::_0_expected, pos, 0, &[u16::from(b'}')]);
                            self.s.pos -= 1;
                        } else {
                            quantifiable = true;
                            continue;
                        }
                    }
                    self.finish_quantifier(start, &mut quantifiable);
                }
                _ if ch == c(b'*') || ch == c(b'+') || ch == c(b'?') => self.finish_quantifier(start, &mut quantifiable),
                _ if ch == c(b'.') => {
                    self.s.pos += 1;
                    quantifiable = true;
                }
                _ if ch == c(b'[') => {
                    self.s.pos += 1;
                    if self.unicode_sets_mode {
                        self.scan_class_set_expression();
                    } else {
                        self.scan_class_ranges();
                    }
                    self.scan_expected_char(b']');
                    quantifiable = true;
                }
                _ if ch == c(b')') && is_in_group => return,
                _ if ch == c(b')') || ch == c(b']') || ch == c(b'}') => {
                    if self.any_unicode_mode || ch == c(b')') {
                        let pos = self.s.pos;
                        self.unexpected(pos, ch);
                    }
                    self.s.pos += 1;
                    quantifiable = true;
                }
                _ if ch == c(b'/') || ch == c(b'|') => return,
                _ => {
                    self.scan_source_character();
                    quantifiable = true;
                }
            }
        }
    }

    fn finish_quantifier(&mut self, start: usize, quantifiable: &mut bool) {
        self.s.pos += 1;
        if self.ch() == c(b'?') {
            self.s.pos += 1;
        }
        if !*quantifiable {
            self.error(d::There_is_nothing_available_for_repetition, start, self.s.pos - start);
        }
        *quantifiable = false;
    }

    /// What follows `(`; whether the group it opens can be repeated.
    fn scan_group_head(&mut self) -> bool {
        if self.ch() != c(b'?') {
            self.number_of_capturing_groups += 1;
            return true;
        }
        self.s.pos += 1;
        let ch = self.ch();
        if ch == c(b'=') || ch == c(b'!') {
            self.s.pos += 1;
            // Annex B lets a lookahead be repeated.
            return !self.any_unicode_mode;
        }
        if ch == c(b'<') {
            let group_name_start = self.s.pos;
            self.s.pos += 1;
            if self.ch() == c(b'=') || self.ch() == c(b'!') {
                self.s.pos += 1;
                return false;
            }
            self.scan_group_name(false);
            self.scan_expected_char(b'>');
            if self.s.language_version < 5 {
                self.error(
                    d::Named_capturing_groups_are_only_available_when_targeting_ES2018_or_later,
                    group_name_start,
                    self.s.pos - group_name_start,
                );
            }
            self.number_of_capturing_groups += 1;
            return true;
        }
        let start = self.s.pos;
        let set = self.scan_pattern_modifiers(0);
        if self.ch() == c(b'-') {
            self.s.pos += 1;
            self.scan_pattern_modifiers(set);
            if self.s.pos == start + 1 {
                self.error(d::Subpattern_flags_must_be_present_when_there_is_a_minus_sign, start, self.s.pos - start);
            }
        }
        self.scan_expected_char(b':');
        true
    }

    fn scan_pattern_modifiers(&mut self, mut current: u32) -> u32 {
        loop {
            let ch = if self.s.pos < self.s.end { code_point_at(self.s.text, self.s.pos) } else { -1 };
            if ch == -1 || !is_identifier_part(ch, self.s.language_version) {
                return current;
            }
            let size = char_size(ch);
            let pos = self.s.pos;
            match flag_of(ch) {
                None => self.error(d::Unknown_regular_expression_flag, pos, size),
                Some(f) if current & f != 0 => self.error(d::Duplicate_regular_expression_flag, pos, size),
                Some(f) if f & flag::MODIFIERS == 0 => {
                    self.error(d::This_regular_expression_flag_cannot_be_toggled_within_a_subpattern, pos, size)
                }
                Some(f) => {
                    current |= f;
                    self.s.check_flag_availability(f, size);
                }
            }
            self.s.pos += size;
        }
    }

    /// What follows a `\` outside a character class.
    fn scan_atom_escape(&mut self) {
        let ch = self.ch();
        if ch == c(b'k') {
            self.s.pos += 1;
            if self.ch() == c(b'<') {
                self.s.pos += 1;
                self.scan_group_name(true);
                self.scan_expected_char(b'>');
            } else if self.any_unicode_mode || self.named_capture_groups {
                let pos = self.s.pos - 2;
                self.error(d::k_must_be_followed_by_a_capturing_group_name_enclosed_in_angle_brackets, pos, 2);
            }
        } else if ch == c(b'q') && self.unicode_sets_mode {
            self.s.pos += 1;
            let pos = self.s.pos - 2;
            self.error(d::q_is_only_available_inside_character_class, pos, 2);
        } else if !self.scan_character_class_escape() && !self.scan_decimal_escape() {
            self.scan_character_escape(true);
        }
    }

    fn scan_decimal_escape(&mut self) -> bool {
        let ch = self.ch();
        if !(c(b'1')..=c(b'9')).contains(&ch) {
            return false;
        }
        let start = self.s.pos;
        let digits = self.scan_digits();
        self.decimal_escapes.push((start, self.s.pos, parse_int(&digits, 10)));
        true
    }

    fn scan_character_escape(&mut self, atom_escape: bool) -> Vec<u16> {
        let ch = self.ch();
        if ch == -1 {
            let pos = self.s.pos - 1;
            self.error(d::Undetermined_character_escape, pos, 1);
            return vec![u16::from(b'\\')];
        }
        if ch == c(b'c') {
            self.s.pos += 1;
            let ch = self.ch();
            if is_ascii_letter(ch) {
                self.s.pos += 1;
                return vec![(ch & 31) as u16];
            }
            if self.any_unicode_mode {
                let pos = self.s.pos - 2;
                self.error(d::c_must_be_followed_by_an_ASCII_letter, pos, 2);
            } else if atom_escape {
                self.s.pos -= 1;
                return vec![u16::from(b'\\')];
            }
            return vec![ch as u16];
        }
        if u8::try_from(ch).is_ok_and(|ch| b"^$/\\.*+?()[]{}|".contains(&ch)) {
            self.s.pos += 1;
            return vec![ch as u16];
        }
        self.s.pos -= 1;
        let mut flags = REGULAR_EXPRESSION | ANNEX_B;
        if self.any_unicode_mode {
            flags |= ANY_UNICODE_MODE;
        }
        if atom_escape {
            flags |= ATOM_ESCAPE;
        }
        self.s.scan_escape_sequence(flags)
    }

    fn scan_group_name(&mut self, is_reference: bool) {
        self.s.token_start = self.s.pos;
        let first = if self.s.pos < self.s.end { code_point_at(self.s.text, self.s.pos) } else { -1 };
        let language_version = self.s.language_version;
        self.s.scan_identifier(first, language_version);
        let start = self.s.token_start;
        let pos = self.s.pos;
        if pos == start {
            self.error(d::Expected_a_capturing_group_name, pos, 0);
            return;
        }
        let name = self.s.token_value.clone();
        if is_reference {
            self.group_name_references.push((start, pos, name));
        } else if self.top_scope.contains(&name) || self.scope_stack.iter().any(|scope| scope.contains(&name)) {
            self.error(d::Named_capturing_groups_with_the_same_name_must_be_mutually_exclusive_to_each_other, start, pos - start);
        } else {
            self.top_scope.insert(name.clone());
            if !self.group_specifiers.contains(&name) {
                self.group_specifiers.push(name);
            }
        }
    }

    fn is_class_content_exit(&self, ch: i32) -> bool {
        ch == c(b']') || ch == -1 || self.s.pos >= self.s.end
    }

    fn scan_class_ranges(&mut self) {
        if self.ch() == c(b'^') {
            self.s.pos += 1;
        }
        loop {
            let ch = self.ch();
            if self.is_class_content_exit(ch) {
                return;
            }
            let min_start = self.s.pos;
            let min = self.scan_class_atom();
            if self.ch() != c(b'-') {
                continue;
            }
            self.s.pos += 1;
            let ch = self.ch();
            if self.is_class_content_exit(ch) {
                return;
            }
            if min.is_empty() && self.any_unicode_mode {
                let length = self.s.pos - 1 - min_start;
                self.error(d::A_character_class_range_must_not_be_bounded_by_another_character_class, min_start, length);
            }
            let max_start = self.s.pos;
            let max = self.scan_class_atom();
            if max.is_empty() && self.any_unicode_mode {
                let length = self.s.pos - max_start;
                self.error(d::A_character_class_range_must_not_be_bounded_by_another_character_class, max_start, length);
                continue;
            }
            if !min.is_empty() {
                self.check_range_order(&min, &max, min_start);
            }
        }
    }

    /// Reports a range of two single characters whose start is past its end.
    fn check_range_order(&mut self, min: &[u16], max: &[u16], start: usize) {
        if min.is_empty() || max.is_empty() {
            return;
        }
        let min_value = code_point_at(min, 0);
        let max_value = code_point_at(max, 0);
        if min.len() == char_size(min_value) && max.len() == char_size(max_value) && min_value > max_value {
            let length = self.s.pos - start;
            self.error(d::Range_out_of_order_in_character_class, start, length);
        }
    }

    fn check_negated_class(&mut self, complement: bool, start: usize) {
        if complement && self.may_contain_strings {
            let length = self.s.pos - start;
            self.error(
                d::Anything_that_would_possibly_match_more_than_a_single_character_is_invalid_inside_a_negated_character_class,
                start,
                length,
            );
        }
    }

    fn mixed_operators(&mut self, pos: usize, length: usize) {
        self.error(d::Operators_must_not_be_mixed_within_a_character_class_Wrap_it_in_a_nested_class_instead, pos, length);
    }

    fn slice(&self, start: usize, end: usize) -> Vec<u16> {
        let text = self.s.text;
        text[start.min(text.len())..end.min(text.len())].to_vec()
    }

    fn at_double_operator(&self) -> bool {
        let text = self.s.text;
        let pos = self.s.pos;
        matches!(text.get(pos..pos + 2), Some([a, b]) if a == b && (*a == u16::from(b'-') || *a == u16::from(b'&')))
    }

    fn scan_class_set_expression(&mut self) {
        let mut complement = false;
        if self.ch() == c(b'^') {
            self.s.pos += 1;
            complement = true;
        }
        let mut expression_may_contain_strings = false;
        let mut ch = self.ch();
        if self.is_class_content_exit(ch) {
            return;
        }
        let mut start = self.s.pos;
        let mut operand: Vec<u16> = Vec::new();
        if self.at_double_operator() {
            let pos = self.s.pos;
            self.error(d::Expected_a_class_set_operand, pos, 0);
            self.may_contain_strings = false;
        } else {
            operand = self.scan_class_set_operand();
        }
        if self.ch() == c(b'-') && self.at(1) == c(b'-') {
            self.check_negated_class(complement, start);
            expression_may_contain_strings = self.may_contain_strings;
            self.scan_class_set_sub_expression(SetOperator::Subtraction);
            self.may_contain_strings = !complement && expression_may_contain_strings;
            return;
        } else if self.ch() == c(b'&') {
            if self.at(1) == c(b'&') {
                self.scan_class_set_sub_expression(SetOperator::Intersection);
                self.check_negated_class(complement, start);
                expression_may_contain_strings = self.may_contain_strings;
                self.may_contain_strings = !complement && expression_may_contain_strings;
                return;
            }
            let pos = self.s.pos;
            self.unexpected(pos, ch);
        } else if self.ch() != c(b'-') {
            self.check_negated_class(complement, start);
            expression_may_contain_strings = self.may_contain_strings;
        }
        loop {
            ch = self.ch();
            if ch == -1 {
                break;
            }
            if ch == c(b'-') {
                self.s.pos += 1;
                ch = self.ch();
                if self.is_class_content_exit(ch) {
                    self.may_contain_strings = !complement && expression_may_contain_strings;
                    return;
                }
                if ch == c(b'-') {
                    self.s.pos += 1;
                    let pos = self.s.pos - 2;
                    self.mixed_operators(pos, 2);
                    start = pos;
                    operand = self.slice(start, self.s.pos);
                    continue;
                }
                if operand.is_empty() {
                    let length = self.s.pos - 1 - start;
                    self.error(d::A_character_class_range_must_not_be_bounded_by_another_character_class, start, length);
                }
                let second_start = self.s.pos;
                let second = self.scan_class_set_operand();
                self.check_negated_class(complement, second_start);
                expression_may_contain_strings |= self.may_contain_strings;
                if second.is_empty() {
                    let length = self.s.pos - second_start;
                    self.error(d::A_character_class_range_must_not_be_bounded_by_another_character_class, second_start, length);
                } else {
                    self.check_range_order(&operand, &second, start);
                }
            } else if ch == c(b'&') {
                start = self.s.pos;
                self.s.pos += 1;
                if self.ch() == c(b'&') {
                    self.s.pos += 1;
                    let pos = self.s.pos - 2;
                    self.mixed_operators(pos, 2);
                    if self.ch() == c(b'&') {
                        let pos = self.s.pos;
                        self.unexpected(pos, ch);
                        self.s.pos += 1;
                    }
                } else {
                    let pos = self.s.pos - 1;
                    self.unexpected(pos, ch);
                }
                operand = self.slice(start, self.s.pos);
                continue;
            }
            let next = self.ch();
            if self.is_class_content_exit(next) {
                break;
            }
            start = self.s.pos;
            if self.at_double_operator() {
                let pos = self.s.pos;
                self.mixed_operators(pos, 2);
                self.s.pos += 2;
                operand = self.slice(start, self.s.pos);
            } else {
                operand = self.scan_class_set_operand();
            }
        }
        self.may_contain_strings = !complement && expression_may_contain_strings;
    }

    fn scan_class_set_sub_expression(&mut self, operator: SetOperator) {
        let mut expression_may_contain_strings = self.may_contain_strings;
        loop {
            let mut ch = self.ch();
            if self.is_class_content_exit(ch) {
                break;
            }
            if ch == c(b'-') {
                self.s.pos += 1;
                if self.ch() == c(b'-') {
                    self.s.pos += 1;
                    if operator != SetOperator::Subtraction {
                        let pos = self.s.pos - 2;
                        self.mixed_operators(pos, 2);
                    }
                } else {
                    let pos = self.s.pos - 1;
                    self.mixed_operators(pos, 1);
                }
            } else if ch == c(b'&') {
                self.s.pos += 1;
                if self.ch() == c(b'&') {
                    self.s.pos += 1;
                    if operator != SetOperator::Intersection {
                        let pos = self.s.pos - 2;
                        self.mixed_operators(pos, 2);
                    }
                    if self.ch() == c(b'&') {
                        let pos = self.s.pos;
                        self.unexpected(pos, ch);
                        self.s.pos += 1;
                    }
                } else {
                    let pos = self.s.pos - 1;
                    self.unexpected(pos, ch);
                }
            } else {
                let expected = if operator == SetOperator::Subtraction { "--" } else { "&&" };
                let pos = self.s.pos;
                self.error_arg(d::_0_expected, pos, 0, &crate::utf16(expected));
            }
            ch = self.ch();
            if self.is_class_content_exit(ch) {
                let pos = self.s.pos;
                self.error(d::Expected_a_class_set_operand, pos, 0);
                break;
            }
            self.scan_class_set_operand();
            expression_may_contain_strings = expression_may_contain_strings && self.may_contain_strings;
        }
        self.may_contain_strings = expression_may_contain_strings;
    }

    /// An operand of a `v` mode class; empty when it is not a single character.
    fn scan_class_set_operand(&mut self) -> Vec<u16> {
        self.may_contain_strings = false;
        let ch = self.ch();
        if ch == -1 {
            return Vec::new();
        }
        if ch == c(b'[') {
            self.s.pos += 1;
            self.scan_class_set_expression();
            self.scan_expected_char(b']');
            return Vec::new();
        }
        if ch == c(b'\\') {
            self.s.pos += 1;
            if self.scan_character_class_escape() {
                return Vec::new();
            }
            if self.ch() == c(b'q') {
                self.s.pos += 1;
                if self.ch() == c(b'{') {
                    self.s.pos += 1;
                    self.scan_class_string_disjunction_contents();
                    self.scan_expected_char(b'}');
                    return Vec::new();
                }
                let pos = self.s.pos - 2;
                self.error(d::q_must_be_followed_by_string_alternatives_enclosed_in_braces, pos, 2);
                return vec![u16::from(b'q')];
            }
            self.s.pos -= 1;
        }
        self.scan_class_set_character()
    }

    fn scan_class_string_disjunction_contents(&mut self) {
        let mut character_count = 0;
        loop {
            let ch = self.ch();
            if ch == -1 {
                return;
            }
            if ch == c(b'}') {
                if character_count != 1 {
                    self.may_contain_strings = true;
                }
                return;
            }
            if ch == c(b'|') {
                if character_count != 1 {
                    self.may_contain_strings = true;
                }
                self.s.pos += 1;
                character_count = 0;
            } else {
                self.scan_class_set_character();
                character_count += 1;
            }
        }
    }

    fn scan_class_set_character(&mut self) -> Vec<u16> {
        let ch = self.ch();
        if ch == -1 {
            return Vec::new();
        }
        if ch == c(b'\\') {
            self.s.pos += 1;
            let next = self.ch();
            if next == c(b'b') {
                self.s.pos += 1;
                return vec![8];
            }
            if u8::try_from(next).is_ok_and(|ch| b"&-!#%,:;<=>@`~".contains(&ch)) {
                self.s.pos += 1;
                return vec![next as u16];
            }
            return self.scan_character_escape(false);
        }
        if ch == self.at(1) && u8::try_from(ch).is_ok_and(|ch| b"&!#%*+,.:;<=>?@`~".contains(&ch)) {
            let pos = self.s.pos;
            self.error(
                d::A_character_class_must_not_contain_a_reserved_double_punctuator_Did_you_mean_to_escape_it_with_backslash,
                pos,
                2,
            );
            self.s.pos += 2;
            return self.slice(pos, pos + 2);
        }
        if u8::try_from(ch).is_ok_and(|ch| b"/()[]{}-|".contains(&ch)) {
            let pos = self.s.pos;
            self.unexpected(pos, ch);
            self.s.pos += 1;
            return vec![ch as u16];
        }
        self.scan_source_character()
    }

    fn scan_class_atom(&mut self) -> Vec<u16> {
        if self.ch() != c(b'\\') {
            return self.scan_source_character();
        }
        self.s.pos += 1;
        let ch = self.ch();
        if ch == c(b'b') {
            self.s.pos += 1;
            return vec![8];
        }
        if ch == c(b'-') {
            self.s.pos += 1;
            return vec![ch as u16];
        }
        if self.scan_character_class_escape() {
            return Vec::new();
        }
        self.scan_character_escape(false)
    }

    /// `\d`, `\p{…}` and the like, after the `\`.
    fn scan_character_class_escape(&mut self) -> bool {
        let start = self.s.pos - 1;
        let ch = self.ch();
        if u8::try_from(ch).is_ok_and(|ch| b"dDsSwW".contains(&ch)) {
            self.s.pos += 1;
            return true;
        }
        if ch != c(b'p') && ch != c(b'P') {
            return false;
        }
        let complement = ch == c(b'P');
        self.s.pos += 1;
        if self.ch() == c(b'{') {
            self.s.pos += 1;
            self.scan_unicode_property(complement);
            self.scan_expected_char(b'}');
            if !self.any_unicode_mode {
                let length = self.s.pos - start;
                self.error(
                    d::Unicode_property_value_expressions_are_only_available_when_the_Unicode_u_flag_or_the_Unicode_Sets_v_flag_is_set,
                    start,
                    length,
                );
            }
        } else if self.any_unicode_mode {
            let pos = self.s.pos - 2;
            self.error_arg(d::_0_must_be_followed_by_a_Unicode_property_value_expression_enclosed_in_braces, pos, 2, &[ch as u16]);
        } else {
            self.s.pos -= 1;
            return false;
        }
        true
    }

    fn suggest<'t>(&mut self, name: &[u16], candidates: impl Iterator<Item = &'t str>, start: usize, length: usize) {
        if let Some(suggestion) = spelling_suggestion(name, candidates) {
            self.error_arg(d::Did_you_mean_0, start, length, &crate::utf16(suggestion));
        }
    }

    fn scan_unicode_property(&mut self, complement: bool) {
        let name_start = self.s.pos;
        let name = self.scan_word_characters();
        let has = |list: &[&str], value: &[u16]| list.iter().any(|v| eq_str(value, v));
        if self.ch() == c(b'=') {
            let property = tables::NON_BINARY_PROPERTIES.iter().find(|(alias, _)| eq_str(&name, alias)).map(|&(_, p)| p);
            let length = self.s.pos - name_start;
            if self.s.pos == name_start {
                self.error(d::Expected_a_Unicode_property_name, name_start, 0);
            } else if property.is_none() {
                self.error(d::Unknown_Unicode_property_name, name_start, length);
                self.suggest(&name, tables::NON_BINARY_PROPERTIES.iter().map(|&(alias, _)| alias), name_start, length);
            }
            self.s.pos += 1;
            let value_start = self.s.pos;
            let value = self.scan_word_characters();
            let length = self.s.pos - value_start;
            let values = property.map(|p| match p {
                "General_Category" => tables::GENERAL_CATEGORY_VALUES,
                "Script" => tables::SCRIPT_VALUES,
                _ => tables::SCRIPT_EXTENSIONS_VALUES,
            });
            if self.s.pos == value_start {
                self.error(d::Expected_a_Unicode_property_value, value_start, 0);
            } else if let Some(values) = values.filter(|values| !has(values, &value)) {
                self.error(d::Unknown_Unicode_property_value, value_start, length);
                self.suggest(&value, values.iter().copied(), value_start, length);
            }
            return;
        }
        let length = self.s.pos - name_start;
        if self.s.pos == name_start {
            self.error(d::Expected_a_Unicode_property_name_or_value, name_start, 0);
        } else if has(tables::BINARY_PROPERTIES_OF_STRINGS, &name) {
            if !self.unicode_sets_mode {
                self.error(
                    d::Any_Unicode_property_that_would_possibly_match_more_than_a_single_character_is_only_available_when_the_Unicode_Sets_v_flag_is_set,
                    name_start,
                    length,
                );
            } else if complement {
                self.error(
                    d::Anything_that_would_possibly_match_more_than_a_single_character_is_invalid_inside_a_negated_character_class,
                    name_start,
                    length,
                );
            } else {
                self.may_contain_strings = true;
            }
        } else if !has(tables::GENERAL_CATEGORY_VALUES, &name) && !has(tables::BINARY_PROPERTIES, &name) {
            self.error(d::Unknown_Unicode_property_name_or_value, name_start, length);
            let candidates = tables::GENERAL_CATEGORY_VALUES
                .iter()
                .chain(tables::BINARY_PROPERTIES)
                .chain(tables::BINARY_PROPERTIES_OF_STRINGS)
                .copied();
            self.suggest(&name, candidates, name_start, length);
        }
    }

    fn scan_digits(&mut self) -> Vec<u16> {
        let start = self.s.pos;
        while is_digit(self.ch()) {
            self.s.pos += 1;
        }
        self.slice(start, self.s.pos)
    }

    fn scan_word_characters(&mut self) -> Vec<u16> {
        let start = self.s.pos;
        while self.ch() != -1 && is_word_character(self.ch()) {
            self.s.pos += 1;
        }
        self.slice(start, self.s.pos)
    }

    fn scan_source_character(&mut self) -> Vec<u16> {
        let size = if self.any_unicode_mode { char_size(code_point_at(self.s.text, self.s.pos)) } else { 1 };
        self.s.pos += size;
        self.slice(self.s.pos - size, self.s.pos)
    }

    fn scan_expected_char(&mut self, expected: u8) {
        if self.ch() == c(expected) {
            self.s.pos += 1;
        } else {
            let pos = self.s.pos;
            self.error_arg(d::_0_expected, pos, 0, &[u16::from(expected)]);
        }
    }
}
