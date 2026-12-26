//! `createScanner` of the pinned TypeScript. The scanner of regular expression bodies that reports
//! errors (`reScanSlashToken(true)`) belongs to the checker and is not ported yet.

use crate::chars::*;
use crate::diagnostic::Message;
use crate::diagnostics as d;
use crate::kind as k;

// TokenFlags
pub const PRECEDING_LINE_BREAK: u32 = 1;
pub const PRECEDING_JSDOC_COMMENT: u32 = 2;
pub const UNTERMINATED: u32 = 4;
pub const EXTENDED_UNICODE_ESCAPE: u32 = 8;
pub const SCIENTIFIC: u32 = 16;
pub const OCTAL: u32 = 32;
pub const HEX_SPECIFIER: u32 = 64;
pub const BINARY_SPECIFIER: u32 = 128;
pub const OCTAL_SPECIFIER: u32 = 256;
pub const CONTAINS_SEPARATOR: u32 = 512;
pub const UNICODE_ESCAPE: u32 = 1024;
pub const CONTAINS_INVALID_ESCAPE: u32 = 2048;
pub const HEX_ESCAPE: u32 = 4096;
pub const CONTAINS_LEADING_ZERO: u32 = 8192;
pub const CONTAINS_INVALID_SEPARATOR: u32 = 16384;
pub const PRECEDING_JSDOC_LEADING_ASTERISKS: u32 = 32768;
pub const NUMERIC_LITERAL_FLAGS: u32 = 25584;
pub const TEMPLATE_LITERAL_LIKE_FLAGS: u32 = 7176;

// EscapeSequenceScanningFlags
const STRING: u32 = 1;
const REPORT_ERRORS: u32 = 2;
const REGULAR_EXPRESSION: u32 = 4;
const ANNEX_B: u32 = 8;
const ANY_UNICODE_MODE: u32 = 16;
const ATOM_ESCAPE: u32 = 32;

mod regular_expression;
pub use regular_expression::check_regular_expression_literal;

/// An error the scanner found; the parser turns it into a diagnostic.
pub struct ScanError {
    pub pos: usize,
    pub length: usize,
    pub message: Message,
    pub arg: Option<Vec<u16>>,
}

/// A `// @ts-ignore` or `// @ts-expect-error` comment.
#[derive(Clone, Copy, Debug)]
pub struct CommentDirective {
    pub pos: usize,
    pub end: usize,
    /// 0 is `@ts-expect-error`, 1 is `@ts-ignore`.
    pub kind: u8,
}

#[derive(Clone)]
pub struct ScannerState {
    pos: usize,
    full_start_pos: usize,
    token_start: usize,
    token: u16,
    token_value: Vec<u16>,
    token_flags: u32,
}

pub struct Scanner<'a> {
    pub text: &'a [u16],
    pub pos: usize,
    end: usize,
    pub full_start_pos: usize,
    pub token_start: usize,
    pub token: u16,
    pub token_value: Vec<u16>,
    pub token_flags: u32,
    pub comment_directives: Vec<CommentDirective>,
    pub errors: Vec<ScanError>,
    skip_js_doc_leading_asterisks: u32,
    pub language_version: u32,
    pub jsx_variant: bool,
    /// Off for the formatter, whose scanner returns whitespace, line breaks and comments as tokens.
    pub skip_trivia: bool,
}

pub fn token_to_string(token: u16) -> &'static str {
    PUNCTUATION.iter().chain(KEYWORDS.iter()).find(|(_, t)| *t == token).map_or("", |(s, _)| *s)
}

pub fn string_to_token(text: &[u16]) -> Option<u16> {
    PUNCTUATION.iter().chain(KEYWORDS.iter()).find(|(s, _)| eq_str(text, s)).map(|(_, t)| *t)
}

pub fn eq_str(text: &[u16], s: &str) -> bool {
    text.len() == s.len() && text.iter().zip(s.bytes()).all(|(&a, b)| a == u16::from(b))
}

/// The keywords, in the order of `textToKeywordObj` (the order spelling suggestions try them).
pub const KEYWORDS: &[(&str, u16)] = &[
    ("abstract", k::ABSTRACT_KEYWORD),
    ("accessor", k::ACCESSOR_KEYWORD),
    ("any", k::ANY_KEYWORD),
    ("as", k::AS_KEYWORD),
    ("asserts", k::ASSERTS_KEYWORD),
    ("assert", k::ASSERT_KEYWORD),
    ("bigint", k::BIG_INT_KEYWORD),
    ("boolean", k::BOOLEAN_KEYWORD),
    ("break", k::BREAK_KEYWORD),
    ("case", k::CASE_KEYWORD),
    ("catch", k::CATCH_KEYWORD),
    ("class", k::CLASS_KEYWORD),
    ("continue", k::CONTINUE_KEYWORD),
    ("const", k::CONST_KEYWORD),
    ("constructor", k::CONSTRUCTOR_KEYWORD),
    ("debugger", k::DEBUGGER_KEYWORD),
    ("declare", k::DECLARE_KEYWORD),
    ("default", k::DEFAULT_KEYWORD),
    ("defer", k::DEFER_KEYWORD),
    ("delete", k::DELETE_KEYWORD),
    ("do", k::DO_KEYWORD),
    ("else", k::ELSE_KEYWORD),
    ("enum", k::ENUM_KEYWORD),
    ("export", k::EXPORT_KEYWORD),
    ("extends", k::EXTENDS_KEYWORD),
    ("false", k::FALSE_KEYWORD),
    ("finally", k::FINALLY_KEYWORD),
    ("for", k::FOR_KEYWORD),
    ("from", k::FROM_KEYWORD),
    ("function", k::FUNCTION_KEYWORD),
    ("get", k::GET_KEYWORD),
    ("if", k::IF_KEYWORD),
    ("implements", k::IMPLEMENTS_KEYWORD),
    ("import", k::IMPORT_KEYWORD),
    ("in", k::IN_KEYWORD),
    ("infer", k::INFER_KEYWORD),
    ("instanceof", k::INSTANCE_OF_KEYWORD),
    ("interface", k::INTERFACE_KEYWORD),
    ("intrinsic", k::INTRINSIC_KEYWORD),
    ("is", k::IS_KEYWORD),
    ("keyof", k::KEY_OF_KEYWORD),
    ("let", k::LET_KEYWORD),
    ("module", k::MODULE_KEYWORD),
    ("namespace", k::NAMESPACE_KEYWORD),
    ("never", k::NEVER_KEYWORD),
    ("new", k::NEW_KEYWORD),
    ("null", k::NULL_KEYWORD),
    ("number", k::NUMBER_KEYWORD),
    ("object", k::OBJECT_KEYWORD),
    ("package", k::PACKAGE_KEYWORD),
    ("private", k::PRIVATE_KEYWORD),
    ("protected", k::PROTECTED_KEYWORD),
    ("public", k::PUBLIC_KEYWORD),
    ("override", k::OVERRIDE_KEYWORD),
    ("out", k::OUT_KEYWORD),
    ("readonly", k::READONLY_KEYWORD),
    ("require", k::REQUIRE_KEYWORD),
    ("global", k::GLOBAL_KEYWORD),
    ("return", k::RETURN_KEYWORD),
    ("satisfies", k::SATISFIES_KEYWORD),
    ("set", k::SET_KEYWORD),
    ("static", k::STATIC_KEYWORD),
    ("string", k::STRING_KEYWORD),
    ("super", k::SUPER_KEYWORD),
    ("switch", k::SWITCH_KEYWORD),
    ("symbol", k::SYMBOL_KEYWORD),
    ("this", k::THIS_KEYWORD),
    ("throw", k::THROW_KEYWORD),
    ("true", k::TRUE_KEYWORD),
    ("try", k::TRY_KEYWORD),
    ("type", k::TYPE_KEYWORD),
    ("typeof", k::TYPE_OF_KEYWORD),
    ("undefined", k::UNDEFINED_KEYWORD),
    ("unique", k::UNIQUE_KEYWORD),
    ("unknown", k::UNKNOWN_KEYWORD),
    ("using", k::USING_KEYWORD),
    ("var", k::VAR_KEYWORD),
    ("void", k::VOID_KEYWORD),
    ("while", k::WHILE_KEYWORD),
    ("with", k::WITH_KEYWORD),
    ("yield", k::YIELD_KEYWORD),
    ("async", k::ASYNC_KEYWORD),
    ("await", k::AWAIT_KEYWORD),
    ("of", k::OF_KEYWORD),
];

const PUNCTUATION: &[(&str, u16)] = &[
    ("{", k::OPEN_BRACE_TOKEN),
    ("}", k::CLOSE_BRACE_TOKEN),
    ("(", k::OPEN_PAREN_TOKEN),
    (")", k::CLOSE_PAREN_TOKEN),
    ("[", k::OPEN_BRACKET_TOKEN),
    ("]", k::CLOSE_BRACKET_TOKEN),
    (".", k::DOT_TOKEN),
    ("...", k::DOT_DOT_DOT_TOKEN),
    (";", k::SEMICOLON_TOKEN),
    (",", k::COMMA_TOKEN),
    ("<", k::LESS_THAN_TOKEN),
    (">", k::GREATER_THAN_TOKEN),
    ("<=", k::LESS_THAN_EQUALS_TOKEN),
    (">=", k::GREATER_THAN_EQUALS_TOKEN),
    ("==", k::EQUALS_EQUALS_TOKEN),
    ("!=", k::EXCLAMATION_EQUALS_TOKEN),
    ("===", k::EQUALS_EQUALS_EQUALS_TOKEN),
    ("!==", k::EXCLAMATION_EQUALS_EQUALS_TOKEN),
    ("=>", k::EQUALS_GREATER_THAN_TOKEN),
    ("+", k::PLUS_TOKEN),
    ("-", k::MINUS_TOKEN),
    ("**", k::ASTERISK_ASTERISK_TOKEN),
    ("*", k::ASTERISK_TOKEN),
    ("/", k::SLASH_TOKEN),
    ("%", k::PERCENT_TOKEN),
    ("++", k::PLUS_PLUS_TOKEN),
    ("--", k::MINUS_MINUS_TOKEN),
    ("<<", k::LESS_THAN_LESS_THAN_TOKEN),
    ("</", k::LESS_THAN_SLASH_TOKEN),
    (">>", k::GREATER_THAN_GREATER_THAN_TOKEN),
    (">>>", k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN),
    ("&", k::AMPERSAND_TOKEN),
    ("|", k::BAR_TOKEN),
    ("^", k::CARET_TOKEN),
    ("!", k::EXCLAMATION_TOKEN),
    ("~", k::TILDE_TOKEN),
    ("&&", k::AMPERSAND_AMPERSAND_TOKEN),
    ("||", k::BAR_BAR_TOKEN),
    ("?", k::QUESTION_TOKEN),
    ("??", k::QUESTION_QUESTION_TOKEN),
    ("?.", k::QUESTION_DOT_TOKEN),
    (":", k::COLON_TOKEN),
    ("=", k::EQUALS_TOKEN),
    ("+=", k::PLUS_EQUALS_TOKEN),
    ("-=", k::MINUS_EQUALS_TOKEN),
    ("*=", k::ASTERISK_EQUALS_TOKEN),
    ("**=", k::ASTERISK_ASTERISK_EQUALS_TOKEN),
    ("/=", k::SLASH_EQUALS_TOKEN),
    ("%=", k::PERCENT_EQUALS_TOKEN),
    ("<<=", k::LESS_THAN_LESS_THAN_EQUALS_TOKEN),
    (">>=", k::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN),
    (">>>=", k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN),
    ("&=", k::AMPERSAND_EQUALS_TOKEN),
    ("|=", k::BAR_EQUALS_TOKEN),
    ("^=", k::CARET_EQUALS_TOKEN),
    ("||=", k::BAR_BAR_EQUALS_TOKEN),
    ("&&=", k::AMPERSAND_AMPERSAND_EQUALS_TOKEN),
    ("??=", k::QUESTION_QUESTION_EQUALS_TOKEN),
    ("@", k::AT_TOKEN),
    ("#", k::HASH_TOKEN),
    ("`", k::BACKTICK_TOKEN),
];

pub fn token_is_identifier_or_keyword(token: u16) -> bool {
    token >= k::IDENTIFIER
}

pub fn is_keyword(token: u16) -> bool {
    (k::BREAK_KEYWORD..=k::DEFER_KEYWORD).contains(&token) || token == k::OF_KEYWORD
}

impl<'a> Scanner<'a> {
    pub fn new(text: &'a [u16], language_version: u32, jsx_variant: bool) -> Self {
        Scanner {
            text,
            pos: 0,
            end: text.len(),
            full_start_pos: 0,
            token_start: 0,
            token: k::UNKNOWN,
            token_value: Vec::new(),
            token_flags: 0,
            comment_directives: Vec::new(),
            errors: Vec::new(),
            skip_js_doc_leading_asterisks: 0,
            language_version,
            jsx_variant,
            skip_trivia: true,
        }
    }

    pub fn has_preceding_line_break(&self) -> bool {
        self.token_flags & PRECEDING_LINE_BREAK != 0
    }
    pub fn has_preceding_jsdoc_comment(&self) -> bool {
        self.token_flags & PRECEDING_JSDOC_COMMENT != 0
    }
    pub fn has_preceding_jsdoc_leading_asterisks(&self) -> bool {
        self.token_flags & PRECEDING_JSDOC_LEADING_ASTERISKS != 0
    }
    pub fn has_unicode_escape(&self) -> bool {
        self.token_flags & UNICODE_ESCAPE != 0
    }
    pub fn has_extended_unicode_escape(&self) -> bool {
        self.token_flags & EXTENDED_UNICODE_ESCAPE != 0
    }
    pub fn is_unterminated(&self) -> bool {
        self.token_flags & UNTERMINATED != 0
    }
    pub fn is_reserved_word(&self) -> bool {
        (k::BREAK_KEYWORD..=k::WITH_KEYWORD).contains(&self.token)
    }
    pub fn token_text(&self) -> &'a [u16] {
        &self.text[self.token_start..self.pos]
    }
    pub fn set_skip_js_doc_leading_asterisks(&mut self, skip: bool) {
        if skip {
            self.skip_js_doc_leading_asterisks += 1;
        } else {
            self.skip_js_doc_leading_asterisks -= 1;
        }
    }

    pub fn save(&self) -> ScannerState {
        ScannerState {
            pos: self.pos,
            full_start_pos: self.full_start_pos,
            token_start: self.token_start,
            token: self.token,
            token_value: self.token_value.clone(),
            token_flags: self.token_flags,
        }
    }

    pub fn restore(&mut self, state: ScannerState) {
        self.pos = state.pos;
        self.full_start_pos = state.full_start_pos;
        self.token_start = state.token_start;
        self.token = state.token;
        self.token_value = state.token_value;
        self.token_flags = state.token_flags;
    }

    pub fn reset_token_state(&mut self, position: usize) {
        self.pos = position;
        self.full_start_pos = position;
        self.token_start = position;
        self.token = k::UNKNOWN;
        self.token_value.clear();
        self.token_flags = 0;
    }

    /// `scanRange`: scans the `length` units from `start` as if they were the whole text.
    pub fn enter_range(&mut self, start: usize, length: usize) -> (ScannerState, usize, usize) {
        let state = self.save();
        let saved_end = self.end;
        let saved_directives = self.comment_directives.len();
        self.end = start + length;
        self.reset_token_state(start);
        (state, saved_end, saved_directives)
    }

    pub fn leave_range(&mut self, saved: (ScannerState, usize, usize)) {
        self.restore(saved.0);
        self.end = saved.1;
        self.comment_directives.truncate(saved.2);
    }

    fn unit(&self, pos: usize) -> i32 {
        at(self.text, pos)
    }
    fn checked(&self, pos: usize) -> i32 {
        if pos < self.end {
            at(self.text, pos)
        } else {
            -1
        }
    }
    fn code_point(&self, pos: usize) -> i32 {
        code_point_at(self.text, pos)
    }
    fn push_slice(&self, out: &mut Vec<u16>, start: usize, end: usize) {
        let end = end.min(self.text.len());
        out.extend_from_slice(&self.text[start.min(end)..end]);
    }

    fn error(&mut self, message: Message) {
        self.errors.push(ScanError { pos: self.pos, length: 0, message, arg: None });
    }
    fn error_at(&mut self, message: Message, pos: usize, length: usize) {
        self.errors.push(ScanError { pos, length, message, arg: None });
    }
    fn error_arg(&mut self, message: Message, pos: usize, length: usize, arg: &str) {
        self.errors.push(ScanError { pos, length, message, arg: Some(crate::utf16(arg)) });
    }

    fn scan_number_fragment(&mut self) -> Vec<u16> {
        let mut start = self.pos;
        let mut allow_separator = false;
        let mut is_previous_token_separator = false;
        let mut result = Vec::new();
        loop {
            let ch = self.unit(self.pos);
            if ch == u(b'_') {
                self.token_flags |= CONTAINS_SEPARATOR;
                if allow_separator {
                    allow_separator = false;
                    is_previous_token_separator = true;
                    self.push_slice(&mut result, start, self.pos);
                } else {
                    self.token_flags |= CONTAINS_INVALID_SEPARATOR;
                    if is_previous_token_separator {
                        self.error_at(d::Multiple_consecutive_numeric_separators_are_not_permitted, self.pos, 1);
                    } else {
                        self.error_at(d::Numeric_separators_are_not_allowed_here, self.pos, 1);
                    }
                }
                self.pos += 1;
                start = self.pos;
                continue;
            }
            if is_digit(ch) {
                allow_separator = true;
                is_previous_token_separator = false;
                self.pos += 1;
                continue;
            }
            break;
        }
        if self.pos > 0 && self.unit(self.pos - 1) == u(b'_') {
            self.token_flags |= CONTAINS_INVALID_SEPARATOR;
            self.error_at(d::Numeric_separators_are_not_allowed_here, self.pos - 1, 1);
        }
        self.push_slice(&mut result, start, self.pos);
        result
    }

    fn scan_number(&mut self) -> u16 {
        let mut start = self.pos;
        let main_fragment;
        if self.unit(self.pos) == u(b'0') {
            self.pos += 1;
            if self.unit(self.pos) == u(b'_') {
                self.token_flags |= CONTAINS_SEPARATOR | CONTAINS_INVALID_SEPARATOR;
                self.error_at(d::Numeric_separators_are_not_allowed_here, self.pos, 1);
                self.pos -= 1;
                main_fragment = self.scan_number_fragment();
            } else if !self.scan_digits() {
                self.token_flags |= CONTAINS_LEADING_ZERO;
                main_fragment = number_to_string(string_to_number(&self.token_value));
            } else if self.token_value.is_empty() {
                main_fragment = vec![u16::from(b'0')];
            } else {
                let value = parse_int(&self.token_value, 8);
                self.token_value = number_to_string(value);
                self.token_flags |= OCTAL;
                let with_minus = self.token == k::MINUS_TOKEN;
                let literal = format!("{}0o{}", if with_minus { "-" } else { "" }, to_radix(value, 8));
                if with_minus {
                    start -= 1;
                }
                self.error_arg(d::Octal_literals_are_not_allowed_Use_the_syntax_0, start, self.pos - start, &literal);
                return k::NUMERIC_LITERAL;
            }
        } else {
            main_fragment = self.scan_number_fragment();
        }
        let mut decimal_fragment: Option<Vec<u16>> = None;
        let mut scientific_fragment: Option<Vec<u16>> = None;
        if self.unit(self.pos) == u(b'.') {
            self.pos += 1;
            decimal_fragment = Some(self.scan_number_fragment());
        }
        let mut end = self.pos;
        if self.unit(self.pos) == u(b'E') || self.unit(self.pos) == u(b'e') {
            self.pos += 1;
            self.token_flags |= SCIENTIFIC;
            if self.unit(self.pos) == u(b'+') || self.unit(self.pos) == u(b'-') {
                self.pos += 1;
            }
            let pre_numeric_part = self.pos;
            let final_fragment = self.scan_number_fragment();
            if final_fragment.is_empty() {
                self.error(d::Digit_expected);
            } else {
                let mut fragment = Vec::new();
                self.push_slice(&mut fragment, end, pre_numeric_part);
                fragment.extend_from_slice(&final_fragment);
                scientific_fragment = Some(fragment);
                end = self.pos;
            }
        }
        let mut result = Vec::new();
        if self.token_flags & CONTAINS_SEPARATOR != 0 {
            result = main_fragment;
            if let Some(decimal) = decimal_fragment.as_ref().filter(|f| !f.is_empty()) {
                result.push(u16::from(b'.'));
                result.extend_from_slice(decimal);
            }
            if let Some(scientific) = &scientific_fragment {
                result.extend_from_slice(scientific);
            }
        } else {
            self.push_slice(&mut result, start, end);
        }
        if self.token_flags & CONTAINS_LEADING_ZERO != 0 {
            self.error_at(d::Decimals_with_leading_zeros_are_not_allowed, start, end - start);
            self.token_value = number_to_string(string_to_number(&result));
            return k::NUMERIC_LITERAL;
        }
        if decimal_fragment.is_some() || self.token_flags & SCIENTIFIC != 0 {
            let is_scientific = decimal_fragment.is_none() && self.token_flags & SCIENTIFIC != 0;
            self.check_for_identifier_start_after_numeric_literal(start, is_scientific);
            self.token_value = number_to_string(string_to_number(&result));
            k::NUMERIC_LITERAL
        } else {
            self.token_value = result;
            let kind = self.check_big_int_suffix();
            self.check_for_identifier_start_after_numeric_literal(start, false);
            kind
        }
    }

    fn check_for_identifier_start_after_numeric_literal(&mut self, numeric_start: usize, is_scientific: bool) {
        if !is_identifier_start(self.code_point(self.pos), self.language_version) {
            return;
        }
        let identifier_start = self.pos;
        let length = self.scan_identifier_parts().len();
        if length == 1 && self.text[identifier_start] == u16::from(b'n') {
            if is_scientific {
                self.error_at(d::A_bigint_literal_cannot_use_exponential_notation, numeric_start, identifier_start - numeric_start + 1);
            } else {
                self.error_at(d::A_bigint_literal_must_be_an_integer, numeric_start, identifier_start - numeric_start + 1);
            }
        } else {
            self.error_at(d::An_identifier_or_keyword_cannot_immediately_follow_a_numeric_literal, identifier_start, length);
            self.pos = identifier_start;
        }
    }

    fn scan_digits(&mut self) -> bool {
        let start = self.pos;
        let mut is_octal = true;
        while is_digit(self.checked(self.pos)) {
            if !is_octal_digit(self.unit(self.pos)) {
                is_octal = false;
            }
            self.pos += 1;
        }
        self.token_value = self.text[start..self.pos].to_vec();
        is_octal
    }

    fn scan_hex_digits(&mut self, min_count: usize, scan_as_many_as_possible: bool, can_have_separators: bool) -> Vec<u16> {
        let mut value = Vec::new();
        let mut allow_separator = false;
        let mut is_previous_token_separator = false;
        while value.len() < min_count || scan_as_many_as_possible {
            let mut ch = self.unit(self.pos);
            if can_have_separators && ch == u(b'_') {
                self.token_flags |= CONTAINS_SEPARATOR;
                if allow_separator {
                    allow_separator = false;
                    is_previous_token_separator = true;
                } else if is_previous_token_separator {
                    self.error_at(d::Multiple_consecutive_numeric_separators_are_not_permitted, self.pos, 1);
                } else {
                    self.error_at(d::Numeric_separators_are_not_allowed_here, self.pos, 1);
                }
                self.pos += 1;
                continue;
            }
            allow_separator = can_have_separators;
            if (u(b'A')..=u(b'F')).contains(&ch) {
                ch += u(b'a') - u(b'A');
            } else if !(is_digit(ch) || (u(b'a')..=u(b'f')).contains(&ch)) {
                break;
            }
            value.push(ch as u16);
            self.pos += 1;
            is_previous_token_separator = false;
        }
        if value.len() < min_count {
            value.clear();
        }
        if self.pos > 0 && self.unit(self.pos - 1) == u(b'_') {
            self.error_at(d::Numeric_separators_are_not_allowed_here, self.pos - 1, 1);
        }
        value
    }

    fn scan_string(&mut self, jsx_attribute_string: bool) -> Vec<u16> {
        let quote = self.unit(self.pos);
        self.pos += 1;
        let mut result = Vec::new();
        let mut start = self.pos;
        loop {
            if self.pos >= self.end {
                self.push_slice(&mut result, start, self.pos);
                self.token_flags |= UNTERMINATED;
                self.error(d::Unterminated_string_literal);
                break;
            }
            let ch = self.unit(self.pos);
            if ch == quote {
                self.push_slice(&mut result, start, self.pos);
                self.pos += 1;
                break;
            }
            if ch == u(b'\\') && !jsx_attribute_string {
                self.push_slice(&mut result, start, self.pos);
                let escape = self.scan_escape_sequence(STRING | REPORT_ERRORS);
                result.extend_from_slice(&escape);
                start = self.pos;
                continue;
            }
            if (ch == 10 || ch == 13) && !jsx_attribute_string {
                self.push_slice(&mut result, start, self.pos);
                self.token_flags |= UNTERMINATED;
                self.error(d::Unterminated_string_literal);
                break;
            }
            self.pos += 1;
        }
        result
    }

    fn scan_template_and_set_token_value(&mut self, should_emit_invalid_escape_error: bool) -> u16 {
        let started_with_backtick = self.unit(self.pos) == u(b'`');
        self.pos += 1;
        let mut start = self.pos;
        let mut contents = Vec::new();
        let resulting_token;
        let whole = if started_with_backtick { k::NO_SUBSTITUTION_TEMPLATE_LITERAL } else { k::TEMPLATE_TAIL };
        loop {
            if self.pos >= self.end {
                self.push_slice(&mut contents, start, self.pos);
                self.token_flags |= UNTERMINATED;
                self.error(d::Unterminated_template_literal);
                resulting_token = whole;
                break;
            }
            let ch = self.unit(self.pos);
            if ch == u(b'`') {
                self.push_slice(&mut contents, start, self.pos);
                self.pos += 1;
                resulting_token = whole;
                break;
            }
            if ch == u(b'$') && self.pos + 1 < self.end && self.unit(self.pos + 1) == u(b'{') {
                self.push_slice(&mut contents, start, self.pos);
                self.pos += 2;
                resulting_token = if started_with_backtick { k::TEMPLATE_HEAD } else { k::TEMPLATE_MIDDLE };
                break;
            }
            if ch == u(b'\\') {
                self.push_slice(&mut contents, start, self.pos);
                let escape = self.scan_escape_sequence(STRING | if should_emit_invalid_escape_error { REPORT_ERRORS } else { 0 });
                contents.extend_from_slice(&escape);
                start = self.pos;
                continue;
            }
            if ch == 13 {
                self.push_slice(&mut contents, start, self.pos);
                self.pos += 1;
                if self.pos < self.end && self.unit(self.pos) == 10 {
                    self.pos += 1;
                }
                contents.push(10);
                start = self.pos;
                continue;
            }
            self.pos += 1;
        }
        self.token_value = contents;
        resulting_token
    }

    fn raw(&self, start: usize) -> Vec<u16> {
        let mut out = Vec::new();
        self.push_slice(&mut out, start, self.pos);
        out
    }

    fn scan_escape_sequence(&mut self, flags: u32) -> Vec<u16> {
        let start = self.pos;
        self.pos += 1;
        if self.pos >= self.end {
            self.error(d::Unexpected_end_of_text);
            return Vec::new();
        }
        let ch = self.unit(self.pos);
        self.pos += 1;
        let report = flags & (REPORT_ERRORS | REGULAR_EXPRESSION) != 0;
        let in_class = flags & REGULAR_EXPRESSION != 0 && flags & ATOM_ESCAPE == 0;
        match ch {
            48..=55 => {
                if ch == u(b'0') && (self.pos >= self.end || !is_digit(self.unit(self.pos))) {
                    return vec![0];
                }
                if ch <= u(b'3') && self.pos < self.end && is_octal_digit(self.unit(self.pos)) {
                    self.pos += 1;
                }
                if self.pos < self.end && is_octal_digit(self.unit(self.pos)) {
                    self.pos += 1;
                }
                self.token_flags |= CONTAINS_INVALID_ESCAPE;
                if report {
                    let code = parse_int(&self.text[start + 1..self.pos], 8) as u32;
                    let hex = format!("\\x{code:02x}");
                    let message = if in_class && ch != u(b'0') {
                        d::Octal_escape_sequences_and_backreferences_are_not_allowed_in_a_character_class_If_this_was_intended_as_an_escape_sequence_use_the_syntax_0_instead
                    } else {
                        d::Octal_escape_sequences_are_not_allowed_Use_the_syntax_0
                    };
                    self.error_arg(message, start, self.pos - start, &hex);
                    return vec![code as u16];
                }
                self.raw(start)
            }
            56 | 57 => {
                self.token_flags |= CONTAINS_INVALID_ESCAPE;
                if report {
                    if in_class {
                        self.error_at(d::Decimal_escape_sequences_and_backreferences_are_not_allowed_in_a_character_class, start, self.pos - start);
                    } else {
                        let arg = self.raw(start);
                        self.errors.push(ScanError {
                            pos: start,
                            length: self.pos - start,
                            message: d::Escape_sequence_0_is_not_allowed,
                            arg: Some(arg),
                        });
                    }
                    return vec![ch as u16];
                }
                self.raw(start)
            }
            98 => vec![8],
            116 => vec![9],
            110 => vec![10],
            118 => vec![11],
            102 => vec![12],
            114 => vec![13],
            39 => vec![39],
            34 => vec![34],
            117 => {
                if self.pos < self.end && self.unit(self.pos) == u(b'{') {
                    self.pos -= 2;
                    let result = self.scan_extended_unicode_escape(report);
                    if flags & (STRING | ANY_UNICODE_MODE) == 0 {
                        self.token_flags |= CONTAINS_INVALID_ESCAPE;
                        if report {
                            self.error_at(d::Unicode_escape_sequences_are_only_available_when_the_Unicode_u_flag_or_the_Unicode_Sets_v_flag_is_set, start, self.pos - start);
                        }
                    }
                    return result;
                }
                while self.pos < start + 6 {
                    if !(self.pos < self.end && is_hex_digit(self.unit(self.pos))) {
                        self.token_flags |= CONTAINS_INVALID_ESCAPE;
                        if report {
                            self.error(d::Hexadecimal_digit_expected);
                        }
                        return self.raw(start);
                    }
                    self.pos += 1;
                }
                self.token_flags |= UNICODE_ESCAPE;
                let value = parse_int(&self.text[start + 2..self.pos], 16) as u16;
                // A surrogate pair written as two escapes is one character in a Unicode expression.
                if flags & ANY_UNICODE_MODE != 0
                    && (0xD800..=0xDBFF).contains(&value)
                    && self.pos + 6 < self.end
                    && self.unit(self.pos) == u(b'\\')
                    && self.unit(self.pos + 1) == u(b'u')
                    && self.unit(self.pos + 2) != u(b'{')
                {
                    let next_start = self.pos;
                    let mut next = self.pos + 2;
                    while next < next_start + 6 {
                        if !is_hex_digit(self.unit(next)) {
                            return vec![value];
                        }
                        next += 1;
                    }
                    let low = parse_int(&self.text[next_start + 2..next], 16) as u16;
                    if (0xDC00..=0xDFFF).contains(&low) {
                        self.pos = next;
                        return vec![value, low];
                    }
                }
                vec![value]
            }
            120 => {
                while self.pos < start + 4 {
                    if !(self.pos < self.end && is_hex_digit(self.unit(self.pos))) {
                        self.token_flags |= CONTAINS_INVALID_ESCAPE;
                        if report {
                            self.error(d::Hexadecimal_digit_expected);
                        }
                        return self.raw(start);
                    }
                    self.pos += 1;
                }
                self.token_flags |= HEX_ESCAPE;
                vec![parse_int(&self.text[start + 2..self.pos], 16) as u16]
            }
            13 | 10 | 8232 | 8233 => {
                if ch == 13 && self.pos < self.end && self.unit(self.pos) == 10 {
                    self.pos += 1;
                }
                Vec::new()
            }
            _ => {
                if flags & ANY_UNICODE_MODE != 0
                    || flags & REGULAR_EXPRESSION != 0 && flags & ANNEX_B == 0 && is_identifier_part(ch, self.language_version)
                {
                    self.error_at(d::This_character_cannot_be_escaped_in_a_regular_expression, self.pos - 2, 2);
                }
                vec![ch as u16]
            }
        }
    }

    fn scan_extended_unicode_escape(&mut self, should_emit_invalid_escape_error: bool) -> Vec<u16> {
        let start = self.pos;
        self.pos += 3;
        let escaped_start = self.pos;
        let digits = self.scan_hex_digits(1, true, false);
        let value = if digits.is_empty() { -1.0 } else { parse_int(&digits, 16) };
        let mut is_invalid = false;
        if value < 0.0 {
            if should_emit_invalid_escape_error {
                self.error(d::Hexadecimal_digit_expected);
            }
            is_invalid = true;
        } else if value > 1114111.0 {
            if should_emit_invalid_escape_error {
                self.error_at(
                    d::An_extended_Unicode_escape_value_must_be_between_0x0_and_0x10FFFF_inclusive,
                    escaped_start,
                    self.pos - escaped_start,
                );
            }
            is_invalid = true;
        }
        if self.pos >= self.end {
            if should_emit_invalid_escape_error {
                self.error(d::Unexpected_end_of_text);
            }
            is_invalid = true;
        } else if self.unit(self.pos) == u(b'}') {
            self.pos += 1;
        } else {
            if should_emit_invalid_escape_error {
                self.error(d::Unterminated_Unicode_escape_sequence);
            }
            is_invalid = true;
        }
        if is_invalid {
            self.token_flags |= CONTAINS_INVALID_ESCAPE;
            return self.raw(start);
        }
        self.token_flags |= EXTENDED_UNICODE_ESCAPE;
        let mut out = Vec::new();
        push_code_point(&mut out, value as u32);
        out
    }

    fn peek_unicode_escape(&mut self) -> i32 {
        if self.pos + 5 < self.end && self.unit(self.pos + 1) == u(b'u') {
            let start = self.pos;
            self.pos += 2;
            let digits = self.scan_hex_digits(4, false, false);
            self.pos = start;
            return if digits.is_empty() { -1 } else { parse_int(&digits, 16) as i32 };
        }
        -1
    }

    fn peek_extended_unicode_escape(&mut self) -> i32 {
        if self.code_point(self.pos + 1) == u(b'u') && self.code_point(self.pos + 2) == u(b'{') {
            let start = self.pos;
            self.pos += 3;
            let digits = self.scan_hex_digits(1, true, false);
            self.pos = start;
            return if digits.is_empty() { -1 } else { parse_int(&digits, 16).min(f64::from(i32::MAX)) as i32 };
        }
        -1
    }

    fn scan_identifier_parts(&mut self) -> Vec<u16> {
        let mut result = Vec::new();
        let mut start = self.pos;
        while self.pos < self.end {
            let mut ch = self.code_point(self.pos);
            if is_identifier_part(ch, self.language_version) {
                self.pos += char_size(ch);
            } else if ch == u(b'\\') {
                ch = self.peek_extended_unicode_escape();
                if ch >= 0 && is_identifier_part(ch, self.language_version) {
                    let escape = self.scan_extended_unicode_escape(true);
                    result.extend_from_slice(&escape);
                    start = self.pos;
                    continue;
                }
                ch = self.peek_unicode_escape();
                if !(ch >= 0 && is_identifier_part(ch, self.language_version)) {
                    break;
                }
                self.token_flags |= UNICODE_ESCAPE;
                self.push_slice(&mut result, start, self.pos);
                push_code_point(&mut result, ch as u32);
                self.pos += 6;
                start = self.pos;
            } else {
                break;
            }
        }
        self.push_slice(&mut result, start, self.pos);
        result
    }

    fn identifier_token(&mut self) -> u16 {
        let len = self.token_value.len();
        if (2..=12).contains(&len) {
            let ch = self.token_value[0];
            if (u16::from(b'a')..=u16::from(b'z')).contains(&ch) {
                if let Some((_, keyword)) = KEYWORDS.iter().find(|(s, _)| eq_str(&self.token_value, s)) {
                    self.token = *keyword;
                    return self.token;
                }
            }
        }
        self.token = k::IDENTIFIER;
        self.token
    }

    fn scan_binary_or_octal_digits(&mut self, base: i32) -> Vec<u16> {
        let mut value = Vec::new();
        let mut separator_allowed = false;
        let mut is_previous_token_separator = false;
        loop {
            let ch = self.unit(self.pos);
            if ch == u(b'_') {
                self.token_flags |= CONTAINS_SEPARATOR;
                if separator_allowed {
                    separator_allowed = false;
                    is_previous_token_separator = true;
                } else if is_previous_token_separator {
                    self.error_at(d::Multiple_consecutive_numeric_separators_are_not_permitted, self.pos, 1);
                } else {
                    self.error_at(d::Numeric_separators_are_not_allowed_here, self.pos, 1);
                }
                self.pos += 1;
                continue;
            }
            separator_allowed = true;
            if !is_digit(ch) || ch - u(b'0') >= base {
                break;
            }
            value.push(self.text[self.pos]);
            self.pos += 1;
            is_previous_token_separator = false;
        }
        if self.pos > 0 && self.unit(self.pos - 1) == u(b'_') {
            self.error_at(d::Numeric_separators_are_not_allowed_here, self.pos - 1, 1);
        }
        value
    }

    fn check_big_int_suffix(&mut self) -> u16 {
        if self.unit(self.pos) == u(b'n') {
            self.token_value.push(u16::from(b'n'));
            if self.token_flags & (BINARY_SPECIFIER | OCTAL_SPECIFIER) != 0 {
                let mut value = crate::utf16(&parse_pseudo_big_int(&self.token_value));
                value.push(u16::from(b'n'));
                self.token_value = value;
            }
            self.pos += 1;
            k::BIG_INT_LITERAL
        } else {
            let value = if self.token_flags & BINARY_SPECIFIER != 0 {
                parse_int(&self.token_value[2..], 2)
            } else if self.token_flags & OCTAL_SPECIFIER != 0 {
                parse_int(&self.token_value[2..], 8)
            } else {
                string_to_number(&self.token_value)
            };
            self.token_value = number_to_string(value);
            k::NUMERIC_LITERAL
        }
    }

    fn comment_directive(&mut self, start: usize, end: usize, multi_line: bool) {
        let text = &self.text[start..end];
        let mut i = 0;
        let unit = |i: usize| at(text, i);
        if multi_line {
            // ^(?:\/|\*)*\s*@(ts-expect-error|ts-ignore), after `trimStart`
            while is_regex_space(unit(i)) {
                i += 1;
            }
            while unit(i) == u(b'/') || unit(i) == u(b'*') {
                i += 1;
            }
        } else {
            // ^\/\/\/?\s*@(ts-expect-error|ts-ignore)
            if unit(0) != u(b'/') || unit(1) != u(b'/') {
                return;
            }
            i = 2;
            if unit(2) == u(b'/') {
                i = 3;
            }
        }
        while is_regex_space(unit(i)) {
            i += 1;
        }
        if unit(i) != u(b'@') {
            return;
        }
        let rest = &text[i + 1..];
        let starts = |s: &str| rest.len() >= s.len() && eq_str(&rest[..s.len()], s);
        let kind = if starts("ts-expect-error") {
            0
        } else if starts("ts-ignore") {
            1
        } else {
            return;
        };
        self.comment_directives.push(CommentDirective { pos: start, end, kind });
    }

    pub fn scan(&mut self) -> u16 {
        self.full_start_pos = self.pos;
        self.token_flags = 0;
        loop {
            self.token_start = self.pos;
            if self.pos >= self.end {
                self.token = k::END_OF_FILE_TOKEN;
                return self.token;
            }
            let ch = self.code_point(self.pos);
            if self.pos == 0 && ch == u(b'#') {
                if let Some(end) = shebang_end(self.text) {
                    self.pos = end;
                    if self.skip_trivia {
                        continue;
                    }
                    self.token = k::SHEBANG_TRIVIA;
                    return self.token;
                }
            }
            let next = self.unit(self.pos + 1);
            let next2 = self.unit(self.pos + 2);
            macro_rules! token {
                ($len:expr, $kind:expr) => {{
                    self.pos += $len;
                    self.token = $kind;
                    return self.token;
                }};
            }
            macro_rules! conflict {
                () => {
                    if is_conflict_marker_trivia(self.text, self.pos) {
                        self.error_at(d::Merge_conflict_marker_encountered, self.pos, 7);
                        self.pos = scan_conflict_marker_trivia(self.text, self.pos);
                        if self.skip_trivia {
                            continue;
                        }
                        self.token = k::CONFLICT_MARKER_TRIVIA;
                        return self.token;
                    }
                };
            }
            match ch {
                10 | 13 => {
                    self.token_flags |= PRECEDING_LINE_BREAK;
                    if self.skip_trivia {
                        self.pos += 1;
                        continue;
                    }
                    self.pos += if ch == 13 && self.pos + 1 < self.end && self.unit(self.pos + 1) == u(b'\n') { 2 } else { 1 };
                    self.token = k::NEW_LINE_TRIVIA;
                    return self.token;
                }
                9 | 11 | 12 | 32 | 160 | 5760 | 8192..=8203 | 8239 | 8287 | 12288 | 65279 => {
                    self.pos += 1;
                    if self.skip_trivia {
                        continue;
                    }
                    while self.pos < self.end && is_white_space_single_line(i32::from(self.unit(self.pos))) {
                        self.pos += 1;
                    }
                    self.token = k::WHITESPACE_TRIVIA;
                    return self.token;
                }
                33 => {
                    if next == u(b'=') {
                        if next2 == u(b'=') {
                            token!(3, k::EXCLAMATION_EQUALS_EQUALS_TOKEN);
                        }
                        token!(2, k::EXCLAMATION_EQUALS_TOKEN);
                    }
                    token!(1, k::EXCLAMATION_TOKEN);
                }
                34 | 39 => {
                    self.token_value = self.scan_string(false);
                    self.token = k::STRING_LITERAL;
                    return self.token;
                }
                96 => {
                    self.token = self.scan_template_and_set_token_value(false);
                    return self.token;
                }
                37 => {
                    if next == u(b'=') {
                        token!(2, k::PERCENT_EQUALS_TOKEN);
                    }
                    token!(1, k::PERCENT_TOKEN);
                }
                38 => {
                    if next == u(b'&') {
                        if next2 == u(b'=') {
                            token!(3, k::AMPERSAND_AMPERSAND_EQUALS_TOKEN);
                        }
                        token!(2, k::AMPERSAND_AMPERSAND_TOKEN);
                    }
                    if next == u(b'=') {
                        token!(2, k::AMPERSAND_EQUALS_TOKEN);
                    }
                    token!(1, k::AMPERSAND_TOKEN);
                }
                40 => token!(1, k::OPEN_PAREN_TOKEN),
                41 => token!(1, k::CLOSE_PAREN_TOKEN),
                42 => {
                    if next == u(b'=') {
                        token!(2, k::ASTERISK_EQUALS_TOKEN);
                    }
                    if next == u(b'*') {
                        if next2 == u(b'=') {
                            token!(3, k::ASTERISK_ASTERISK_EQUALS_TOKEN);
                        }
                        token!(2, k::ASTERISK_ASTERISK_TOKEN);
                    }
                    self.pos += 1;
                    if self.skip_js_doc_leading_asterisks > 0
                        && self.token_flags & PRECEDING_JSDOC_LEADING_ASTERISKS == 0
                        && self.token_flags & PRECEDING_LINE_BREAK != 0
                    {
                        self.token_flags |= PRECEDING_JSDOC_LEADING_ASTERISKS;
                        continue;
                    }
                    self.token = k::ASTERISK_TOKEN;
                    return self.token;
                }
                43 => {
                    if next == u(b'+') {
                        token!(2, k::PLUS_PLUS_TOKEN);
                    }
                    if next == u(b'=') {
                        token!(2, k::PLUS_EQUALS_TOKEN);
                    }
                    token!(1, k::PLUS_TOKEN);
                }
                44 => token!(1, k::COMMA_TOKEN),
                45 => {
                    if next == u(b'-') {
                        token!(2, k::MINUS_MINUS_TOKEN);
                    }
                    if next == u(b'=') {
                        token!(2, k::MINUS_EQUALS_TOKEN);
                    }
                    token!(1, k::MINUS_TOKEN);
                }
                46 => {
                    if is_digit(next) {
                        self.scan_number();
                        self.token = k::NUMERIC_LITERAL;
                        return self.token;
                    }
                    if next == u(b'.') && next2 == u(b'.') {
                        token!(3, k::DOT_DOT_DOT_TOKEN);
                    }
                    token!(1, k::DOT_TOKEN);
                }
                47 => {
                    if next == u(b'/') {
                        self.pos += 2;
                        while self.pos < self.end {
                            if is_line_break(self.unit(self.pos)) {
                                break;
                            }
                            self.pos += 1;
                        }
                        self.comment_directive(self.token_start, self.pos, false);
                        if self.skip_trivia {
                            continue;
                        }
                        self.token = k::SINGLE_LINE_COMMENT_TRIVIA;
                        return self.token;
                    }
                    if next == u(b'*') {
                        self.pos += 2;
                        let is_js_doc = self.unit(self.pos) == u(b'*') && self.unit(self.pos + 1) != u(b'/');
                        let mut comment_closed = false;
                        let mut last_line_start = self.token_start;
                        while self.pos < self.end {
                            let ch = self.unit(self.pos);
                            if ch == u(b'*') && self.unit(self.pos + 1) == u(b'/') {
                                self.pos += 2;
                                comment_closed = true;
                                break;
                            }
                            self.pos += 1;
                            if is_line_break(ch) {
                                last_line_start = self.pos;
                                self.token_flags |= PRECEDING_LINE_BREAK;
                            }
                        }
                        // The worker parses every JSDoc comment (`JSDocParsingMode.ParseAll`).
                        if is_js_doc {
                            self.token_flags |= PRECEDING_JSDOC_COMMENT;
                        }
                        let end = self.pos.min(self.text.len());
                        self.comment_directive(last_line_start, end, true);
                        if !comment_closed {
                            self.error(d::Asterisk_Slash_expected);
                        }
                        if self.skip_trivia {
                            continue;
                        }
                        if !comment_closed {
                            self.token_flags |= UNTERMINATED;
                        }
                        self.token = k::MULTI_LINE_COMMENT_TRIVIA;
                        return self.token;
                    }
                    if next == u(b'=') {
                        token!(2, k::SLASH_EQUALS_TOKEN);
                    }
                    token!(1, k::SLASH_TOKEN);
                }
                48..=57 => {
                    if ch == u(b'0') && self.pos + 2 < self.end && (next == u(b'X') || next == u(b'x')) {
                        self.pos += 2;
                        let mut digits = self.scan_hex_digits(1, true, true);
                        if digits.is_empty() {
                            self.error(d::Hexadecimal_digit_expected);
                            digits = vec![u16::from(b'0')];
                        }
                        self.token_value = crate::utf16("0x");
                        self.token_value.extend_from_slice(&digits);
                        self.token_flags |= HEX_SPECIFIER;
                        self.token = self.check_big_int_suffix();
                        return self.token;
                    } else if ch == u(b'0') && self.pos + 2 < self.end && (next == u(b'B') || next == u(b'b')) {
                        self.pos += 2;
                        let mut digits = self.scan_binary_or_octal_digits(2);
                        if digits.is_empty() {
                            self.error(d::Binary_digit_expected);
                            digits = vec![u16::from(b'0')];
                        }
                        self.token_value = crate::utf16("0b");
                        self.token_value.extend_from_slice(&digits);
                        self.token_flags |= BINARY_SPECIFIER;
                        self.token = self.check_big_int_suffix();
                        return self.token;
                    } else if ch == u(b'0') && self.pos + 2 < self.end && (next == u(b'O') || next == u(b'o')) {
                        self.pos += 2;
                        let mut digits = self.scan_binary_or_octal_digits(8);
                        if digits.is_empty() {
                            self.error(d::Octal_digit_expected);
                            digits = vec![u16::from(b'0')];
                        }
                        self.token_value = crate::utf16("0o");
                        self.token_value.extend_from_slice(&digits);
                        self.token_flags |= OCTAL_SPECIFIER;
                        self.token = self.check_big_int_suffix();
                        return self.token;
                    }
                    self.token = self.scan_number();
                    return self.token;
                }
                58 => token!(1, k::COLON_TOKEN),
                59 => token!(1, k::SEMICOLON_TOKEN),
                60 => {
                    conflict!();
                    if next == u(b'<') {
                        if next2 == u(b'=') {
                            token!(3, k::LESS_THAN_LESS_THAN_EQUALS_TOKEN);
                        }
                        token!(2, k::LESS_THAN_LESS_THAN_TOKEN);
                    }
                    if next == u(b'=') {
                        token!(2, k::LESS_THAN_EQUALS_TOKEN);
                    }
                    if self.jsx_variant && next == u(b'/') && next2 != u(b'*') {
                        token!(2, k::LESS_THAN_SLASH_TOKEN);
                    }
                    token!(1, k::LESS_THAN_TOKEN);
                }
                61 => {
                    conflict!();
                    if next == u(b'=') {
                        if next2 == u(b'=') {
                            token!(3, k::EQUALS_EQUALS_EQUALS_TOKEN);
                        }
                        token!(2, k::EQUALS_EQUALS_TOKEN);
                    }
                    if next == u(b'>') {
                        token!(2, k::EQUALS_GREATER_THAN_TOKEN);
                    }
                    token!(1, k::EQUALS_TOKEN);
                }
                62 => {
                    conflict!();
                    token!(1, k::GREATER_THAN_TOKEN);
                }
                63 => {
                    if next == u(b'.') && !is_digit(next2) {
                        token!(2, k::QUESTION_DOT_TOKEN);
                    }
                    if next == u(b'?') {
                        if next2 == u(b'=') {
                            token!(3, k::QUESTION_QUESTION_EQUALS_TOKEN);
                        }
                        token!(2, k::QUESTION_QUESTION_TOKEN);
                    }
                    token!(1, k::QUESTION_TOKEN);
                }
                91 => token!(1, k::OPEN_BRACKET_TOKEN),
                93 => token!(1, k::CLOSE_BRACKET_TOKEN),
                94 => {
                    if next == u(b'=') {
                        token!(2, k::CARET_EQUALS_TOKEN);
                    }
                    token!(1, k::CARET_TOKEN);
                }
                123 => token!(1, k::OPEN_BRACE_TOKEN),
                124 => {
                    conflict!();
                    if next == u(b'|') {
                        if next2 == u(b'=') {
                            token!(3, k::BAR_BAR_EQUALS_TOKEN);
                        }
                        token!(2, k::BAR_BAR_TOKEN);
                    }
                    if next == u(b'=') {
                        token!(2, k::BAR_EQUALS_TOKEN);
                    }
                    token!(1, k::BAR_TOKEN);
                }
                125 => token!(1, k::CLOSE_BRACE_TOKEN),
                126 => token!(1, k::TILDE_TOKEN),
                64 => token!(1, k::AT_TOKEN),
                92 => {
                    let extended = self.peek_extended_unicode_escape();
                    if extended >= 0 && is_identifier_start(extended, self.language_version) {
                        let mut value = self.scan_extended_unicode_escape(true);
                        value.extend(self.scan_identifier_parts());
                        self.token_value = value;
                        return self.identifier_token();
                    }
                    let cooked = self.peek_unicode_escape();
                    if cooked >= 0 && is_identifier_start(cooked, self.language_version) {
                        self.pos += 6;
                        self.token_flags |= UNICODE_ESCAPE;
                        let mut value = vec![cooked as u16];
                        value.extend(self.scan_identifier_parts());
                        self.token_value = value;
                        return self.identifier_token();
                    }
                    self.error(d::Invalid_character);
                    token!(1, k::UNKNOWN);
                }
                35 => {
                    if self.pos != 0 && next == u(b'!') {
                        self.error_at(d::can_only_be_used_at_the_start_of_a_file, self.pos, 2);
                        token!(1, k::UNKNOWN);
                    }
                    let char_after_hash = self.code_point(self.pos + 1);
                    if char_after_hash == u(b'\\') {
                        self.pos += 1;
                        let extended = self.peek_extended_unicode_escape();
                        if extended >= 0 && is_identifier_start(extended, self.language_version) {
                            let mut value = vec![u16::from(b'#')];
                            value.extend(self.scan_extended_unicode_escape(true));
                            value.extend(self.scan_identifier_parts());
                            self.token_value = value;
                            self.token = k::PRIVATE_IDENTIFIER;
                            return self.token;
                        }
                        let cooked = self.peek_unicode_escape();
                        if cooked >= 0 && is_identifier_start(cooked, self.language_version) {
                            self.pos += 6;
                            self.token_flags |= UNICODE_ESCAPE;
                            let mut value = vec![u16::from(b'#'), cooked as u16];
                            value.extend(self.scan_identifier_parts());
                            self.token_value = value;
                            self.token = k::PRIVATE_IDENTIFIER;
                            return self.token;
                        }
                        self.pos -= 1;
                    }
                    if is_identifier_start(char_after_hash, self.language_version) {
                        self.pos += 1;
                        self.scan_identifier(char_after_hash, self.language_version);
                    } else {
                        self.token_value = vec![u16::from(b'#')];
                        self.error_at(d::Invalid_character, self.pos, 1);
                        self.pos += 1;
                    }
                    self.token = k::PRIVATE_IDENTIFIER;
                    return self.token;
                }
                65533 => {
                    self.error_at(d::File_appears_to_be_binary, 0, 0);
                    self.pos = self.end;
                    self.token = k::NON_TEXT_FILE_MARKER_TRIVIA;
                    return self.token;
                }
                _ => {
                    if self.scan_identifier(ch, self.language_version) {
                        return self.token;
                    } else if is_white_space_single_line(ch) {
                        self.pos += char_size(ch);
                        continue;
                    } else if is_line_break(ch) {
                        self.token_flags |= PRECEDING_LINE_BREAK;
                        self.pos += char_size(ch);
                        continue;
                    }
                    let size = char_size(ch);
                    self.error_at(d::Invalid_character, self.pos, size);
                    self.pos += size;
                    self.token = k::UNKNOWN;
                    return self.token;
                }
            }
        }
    }

    pub fn re_scan_invalid_identifier(&mut self) -> u16 {
        self.pos = self.full_start_pos;
        self.token_start = self.full_start_pos;
        self.token_flags = 0;
        let ch = self.code_point(self.pos);
        if self.scan_identifier(ch, 99) {
            return self.token;
        }
        self.pos += char_size(ch);
        self.token
    }

    fn scan_identifier(&mut self, start_character: i32, language_version: u32) -> bool {
        let mut ch = start_character;
        if !is_identifier_start(ch, language_version) {
            return false;
        }
        self.pos += char_size(ch);
        while self.pos < self.end {
            ch = self.code_point(self.pos);
            if !is_identifier_part(ch, language_version) {
                break;
            }
            self.pos += char_size(ch);
        }
        self.token_value = self.text[self.token_start..self.pos].to_vec();
        if ch == u(b'\\') {
            let parts = self.scan_identifier_parts();
            self.token_value.extend(parts);
        }
        self.identifier_token();
        true
    }

    pub fn re_scan_greater_token(&mut self) -> u16 {
        if self.token == k::GREATER_THAN_TOKEN {
            if self.unit(self.pos) == u(b'>') {
                if self.unit(self.pos + 1) == u(b'>') {
                    if self.unit(self.pos + 2) == u(b'=') {
                        self.pos += 3;
                        self.token = k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN;
                    } else {
                        self.pos += 2;
                        self.token = k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN;
                    }
                    return self.token;
                }
                if self.unit(self.pos + 1) == u(b'=') {
                    self.pos += 2;
                    self.token = k::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN;
                    return self.token;
                }
                self.pos += 1;
                self.token = k::GREATER_THAN_GREATER_THAN_TOKEN;
                return self.token;
            }
            if self.unit(self.pos) == u(b'=') {
                self.pos += 1;
                self.token = k::GREATER_THAN_EQUALS_TOKEN;
            }
        }
        self.token
    }

    pub fn re_scan_asterisk_equals_token(&mut self) -> u16 {
        self.pos = self.token_start + 1;
        self.token = k::EQUALS_TOKEN;
        self.token
    }

    /// `reScanSlashToken` without `reportErrors`, as the parser calls it.
    pub fn re_scan_slash_token(&mut self) -> u16 {
        if self.token == k::SLASH_TOKEN || self.token == k::SLASH_EQUALS_TOKEN {
            let start_of_body = self.token_start + 1;
            self.pos = start_of_body;
            let mut in_escape = false;
            let mut in_character_class = false;
            loop {
                let ch = self.checked(self.pos);
                if ch == -1 || is_line_break(ch) {
                    self.token_flags |= UNTERMINATED;
                    break;
                }
                if in_escape {
                    in_escape = false;
                } else if ch == u(b'/') && !in_character_class {
                    break;
                } else if ch == u(b'[') {
                    in_character_class = true;
                } else if ch == u(b'\\') {
                    in_escape = true;
                } else if ch == u(b']') {
                    in_character_class = false;
                }
                self.pos += 1;
            }
            let end_of_body = self.pos;
            if self.token_flags & UNTERMINATED != 0 {
                self.pos = start_of_body;
                in_escape = false;
                let mut class_depth = 0u32;
                let mut in_decimal_quantifier = false;
                let mut group_depth = 0u32;
                while self.pos < end_of_body {
                    let ch = self.unit(self.pos);
                    if in_escape {
                        in_escape = false;
                    } else if ch == u(b'\\') {
                        in_escape = true;
                    } else if ch == u(b'[') {
                        class_depth += 1;
                    } else if ch == u(b']') && class_depth > 0 {
                        class_depth -= 1;
                    } else if class_depth == 0 {
                        if ch == u(b'{') {
                            in_decimal_quantifier = true;
                        } else if ch == u(b'}') && in_decimal_quantifier {
                            in_decimal_quantifier = false;
                        } else if !in_decimal_quantifier {
                            if ch == u(b'(') {
                                group_depth += 1;
                            } else if ch == u(b')') && group_depth > 0 {
                                group_depth -= 1;
                            } else if ch == u(b')') || ch == u(b']') || ch == u(b'}') {
                                break;
                            }
                        }
                    }
                    self.pos += 1;
                }
                while is_white_space_like(self.checked(self.pos - 1)) || self.checked(self.pos - 1) == u(b';') {
                    self.pos -= 1;
                }
                self.error_at(d::Unterminated_regular_expression_literal, self.token_start, self.pos - self.token_start);
            } else {
                self.pos += 1;
                loop {
                    let ch = if self.pos < self.end { self.code_point(self.pos) } else { -1 };
                    if ch == -1 || !is_identifier_part(ch, self.language_version) {
                        break;
                    }
                    self.pos += char_size(ch);
                }
            }
            self.token_value = self.text[self.token_start..self.pos].to_vec();
            self.token = k::REGULAR_EXPRESSION_LITERAL;
        }
        self.token
    }

    pub fn re_scan_template_token(&mut self, is_tagged_template: bool) -> u16 {
        self.pos = self.token_start;
        self.token = self.scan_template_and_set_token_value(!is_tagged_template);
        self.token
    }

    pub fn re_scan_template_head_or_no_substitution(&mut self) -> u16 {
        self.pos = self.token_start;
        self.token = self.scan_template_and_set_token_value(true);
        self.token
    }

    pub fn re_scan_jsx_token(&mut self) -> u16 {
        self.pos = self.full_start_pos;
        self.token_start = self.full_start_pos;
        self.token = self.scan_jsx_token();
        self.token
    }

    pub fn re_scan_less_than_token(&mut self) -> u16 {
        if self.token == k::LESS_THAN_LESS_THAN_TOKEN {
            self.pos = self.token_start + 1;
            self.token = k::LESS_THAN_TOKEN;
        }
        self.token
    }

    pub fn re_scan_hash_token(&mut self) -> u16 {
        if self.token == k::PRIVATE_IDENTIFIER {
            self.pos = self.token_start + 1;
            self.token = k::HASH_TOKEN;
        }
        self.token
    }

    pub fn re_scan_question_token(&mut self) -> u16 {
        self.pos = self.token_start + 1;
        self.token = k::QUESTION_TOKEN;
        self.token
    }

    pub fn scan_jsx_token(&mut self) -> u16 {
        self.scan_jsx_token_with(true)
    }

    /// `reScanJsxToken(false)`, which ends JSX text at a line break after its first character.
    pub fn re_scan_jsx_token_single_line(&mut self) -> u16 {
        self.pos = self.full_start_pos;
        self.token_start = self.full_start_pos;
        self.scan_jsx_token_with(false)
    }

    fn scan_jsx_token_with(&mut self, allow_multiline: bool) -> u16 {
        self.full_start_pos = self.pos;
        self.token_start = self.pos;
        if self.pos >= self.end {
            self.token = k::END_OF_FILE_TOKEN;
            return self.token;
        }
        let mut ch = self.unit(self.pos);
        if ch == u(b'<') {
            if self.unit(self.pos + 1) == u(b'/') {
                self.pos += 2;
                self.token = k::LESS_THAN_SLASH_TOKEN;
            } else {
                self.pos += 1;
                self.token = k::LESS_THAN_TOKEN;
            }
            return self.token;
        }
        if ch == u(b'{') {
            self.pos += 1;
            self.token = k::OPEN_BRACE_TOKEN;
            return self.token;
        }
        let mut first_non_whitespace: i64 = 0;
        while self.pos < self.end {
            ch = self.unit(self.pos);
            if ch == u(b'{') {
                break;
            }
            if ch == u(b'<') {
                if is_conflict_marker_trivia(self.text, self.pos) {
                    self.error_at(d::Merge_conflict_marker_encountered, self.pos, 7);
                    self.pos = scan_conflict_marker_trivia(self.text, self.pos);
                    self.token = k::CONFLICT_MARKER_TRIVIA;
                    return self.token;
                }
                break;
            }
            if ch == u(b'>') {
                self.error_at(d::Unexpected_token_Did_you_mean_or_gt, self.pos, 1);
            }
            if ch == u(b'}') {
                self.error_at(d::Unexpected_token_Did_you_mean_or_rbrace, self.pos, 1);
            }
            if is_line_break(ch) && first_non_whitespace == 0 {
                first_non_whitespace = -1;
            } else if !allow_multiline && is_line_break(ch) && first_non_whitespace > 0 {
                break;
            } else if !is_white_space_like(ch) {
                first_non_whitespace = self.pos as i64;
            }
            self.pos += 1;
        }
        self.token_value = self.text[self.full_start_pos..self.pos].to_vec();
        self.token = if first_non_whitespace == -1 { k::JSX_TEXT_ALL_WHITE_SPACES } else { k::JSX_TEXT };
        self.token
    }

    pub fn scan_jsx_identifier(&mut self) -> u16 {
        if token_is_identifier_or_keyword(self.token) {
            while self.pos < self.end {
                if self.unit(self.pos) == u(b'-') {
                    self.token_value.push(u16::from(b'-'));
                    self.pos += 1;
                    continue;
                }
                let old_pos = self.pos;
                let parts = self.scan_identifier_parts();
                self.token_value.extend(parts);
                if self.pos == old_pos {
                    break;
                }
            }
            return self.identifier_token();
        }
        self.token
    }

    /// `reScanJsxAttributeValue`
    pub fn re_scan_jsx_attribute_value(&mut self) -> u16 {
        self.pos = self.full_start_pos;
        self.token_start = self.full_start_pos;
        self.scan_jsx_attribute_value()
    }

    pub fn scan_jsx_attribute_value(&mut self) -> u16 {
        self.full_start_pos = self.pos;
        let ch = self.unit(self.pos);
        if ch == u(b'"') || ch == u(b'\'') {
            self.token_value = self.scan_string(true);
            self.token = k::STRING_LITERAL;
            self.token
        } else {
            self.scan()
        }
    }

    pub fn scan_js_doc_comment_text_token(&mut self, in_backticks: bool) -> u16 {
        self.full_start_pos = self.pos;
        self.token_start = self.pos;
        self.token_flags = 0;
        if self.pos >= self.end {
            self.token = k::END_OF_FILE_TOKEN;
            return self.token;
        }
        let mut ch = self.unit(self.pos);
        while self.pos < self.end && !is_line_break(ch) && ch != u(b'`') {
            if !in_backticks {
                if ch == u(b'{') {
                    break;
                } else if ch == u(b'@')
                    && self.pos >= 1
                    && is_white_space_single_line(self.unit(self.pos - 1))
                    && !(self.pos + 1 < self.end && is_white_space_like(self.unit(self.pos + 1)))
                {
                    break;
                }
            }
            self.pos += 1;
            ch = self.code_point(self.pos);
        }
        if self.pos == self.token_start {
            return self.scan_js_doc_token();
        }
        self.token_value = self.text[self.token_start..self.pos].to_vec();
        self.token = k::JS_DOC_COMMENT_TEXT_TOKEN;
        self.token
    }

    pub fn scan_js_doc_token(&mut self) -> u16 {
        self.full_start_pos = self.pos;
        self.token_start = self.pos;
        self.token_flags = 0;
        if self.pos >= self.end {
            self.token = k::END_OF_FILE_TOKEN;
            return self.token;
        }
        let ch = self.code_point(self.pos);
        self.pos += char_size(ch);
        let simple = match ch {
            9 | 11 | 12 | 32 => {
                while self.pos < self.end && is_white_space_single_line(self.unit(self.pos)) {
                    self.pos += 1;
                }
                Some(k::WHITESPACE_TRIVIA)
            }
            64 => Some(k::AT_TOKEN),
            13 | 10 => {
                if ch == 13 && self.unit(self.pos) == 10 {
                    self.pos += 1;
                }
                self.token_flags |= PRECEDING_LINE_BREAK;
                Some(k::NEW_LINE_TRIVIA)
            }
            42 => Some(k::ASTERISK_TOKEN),
            123 => Some(k::OPEN_BRACE_TOKEN),
            125 => Some(k::CLOSE_BRACE_TOKEN),
            91 => Some(k::OPEN_BRACKET_TOKEN),
            93 => Some(k::CLOSE_BRACKET_TOKEN),
            40 => Some(k::OPEN_PAREN_TOKEN),
            41 => Some(k::CLOSE_PAREN_TOKEN),
            60 => Some(k::LESS_THAN_TOKEN),
            62 => Some(k::GREATER_THAN_TOKEN),
            61 => Some(k::EQUALS_TOKEN),
            44 => Some(k::COMMA_TOKEN),
            46 => Some(k::DOT_TOKEN),
            96 => Some(k::BACKTICK_TOKEN),
            35 => Some(k::HASH_TOKEN),
            92 => {
                self.pos -= 1;
                let extended = self.peek_extended_unicode_escape();
                if extended >= 0 && is_identifier_start(extended, self.language_version) {
                    let mut value = self.scan_extended_unicode_escape(true);
                    value.extend(self.scan_identifier_parts());
                    self.token_value = value;
                    return self.identifier_token();
                }
                let cooked = self.peek_unicode_escape();
                if cooked >= 0 && is_identifier_start(cooked, self.language_version) {
                    self.pos += 6;
                    self.token_flags |= UNICODE_ESCAPE;
                    let mut value = vec![cooked as u16];
                    value.extend(self.scan_identifier_parts());
                    self.token_value = value;
                    return self.identifier_token();
                }
                self.pos += 1;
                Some(k::UNKNOWN)
            }
            _ => None,
        };
        if let Some(token) = simple {
            self.token = token;
            return token;
        }
        if is_identifier_start(ch, self.language_version) {
            let mut current = ch;
            while self.pos < self.end {
                current = self.code_point(self.pos);
                if !(is_identifier_part(current, self.language_version) || current == u(b'-')) {
                    break;
                }
                self.pos += char_size(current);
            }
            self.token_value = self.text[self.token_start..self.pos].to_vec();
            if current == u(b'\\') {
                let parts = self.scan_identifier_parts();
                self.token_value.extend(parts);
            }
            self.identifier_token()
        } else {
            self.token = k::UNKNOWN;
            self.token
        }
    }
}

/// `parseInt(text, radix)` for the digit strings the scanner passes.
pub fn parse_int(text: &[u16], radix: u32) -> f64 {
    let mut value = 0.0;
    let mut any = false;
    for &unit in text {
        let digit = match char::from_u32(u32::from(unit)).and_then(|c| c.to_digit(radix)) {
            Some(d) => d,
            None => break,
        };
        value = value * f64::from(radix) + f64::from(digit);
        any = true;
    }
    if any {
        value
    } else {
        f64::NAN
    }
}

/// `+text` for a numeric literal without separators.
pub fn string_to_number(text: &[u16]) -> f64 {
    let s = String::from_utf16_lossy(text);
    let radix = match s.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0b" | "0B") => Some(2),
        Some("0o" | "0O") => Some(8),
        _ => None,
    };
    if let Some(radix) = radix {
        let digits: Vec<u16> = s.encode_utf16().skip(2).collect();
        if digits.iter().all(|&c| char::from_u32(u32::from(c)).is_some_and(|c| c.is_digit(radix))) && !digits.is_empty() {
            return parse_int(&digits, radix);
        }
        return f64::NAN;
    }
    if s.is_empty() {
        return 0.0;
    }
    s.parse::<f64>().unwrap_or(f64::NAN)
}

/// `"" + value`, as ECMAScript's `Number::toString`.
pub fn number_to_string(value: f64) -> Vec<u16> {
    crate::utf16(&format_number(value))
}

fn format_number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    if value < 0.0 {
        return format!("-{}", format_number(-value));
    }
    if value.is_infinite() {
        return "Infinity".to_string();
    }
    // The shortest digits that round-trip, and the decimal exponent.
    let shortest = format!("{value:e}");
    let (mantissa, exponent) = shortest.split_once('e').unwrap_or((&shortest, "0"));
    let digits: String = mantissa.chars().filter(|&c| c != '.').collect();
    let k = digits.len() as i32;
    let n = exponent.parse::<i32>().unwrap_or(0) + 1;
    if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let sign = if n > 0 { '+' } else { '-' };
        let e = (n - 1).abs();
        if k == 1 {
            format!("{digits}e{sign}{e}")
        } else {
            format!("{}.{}e{sign}{e}", &digits[..1], &digits[1..])
        }
    }
}

/// `value.toString(radix)` for a non-negative integer.
fn to_radix(value: f64, radix: u32) -> String {
    let mut digits = Vec::new();
    let mut rest = value.trunc();
    loop {
        let digit = (rest % f64::from(radix)) as u32;
        digits.push(char::from_digit(digit, radix).unwrap_or('0'));
        rest = (rest / f64::from(radix)).trunc();
        if rest < 1.0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

/// `parsePseudoBigInt`: the decimal digits of a binary, octal or hexadecimal BigInt literal.
pub fn parse_pseudo_big_int(value: &[u16]) -> String {
    let log2_base = match value.get(1).map(|&c| c as u8 as char) {
        Some('b' | 'B') => 1,
        Some('o' | 'O') => 3,
        Some('x' | 'X') => 4,
        _ => {
            let end = value.len() - 1;
            let mut start = 0;
            while value.get(start) == Some(&u16::from(b'0')) {
                start += 1;
            }
            let digits = if start < end { String::from_utf16_lossy(&value[start..end]) } else { String::new() };
            return if digits.is_empty() { "0".to_string() } else { digits };
        }
    };
    let end = value.len() - 1;
    let bits = (end - 2) * log2_base;
    let mut segments = vec![0u16; (bits >> 4) + usize::from(bits & 15 != 0)];
    let mut bit_offset = 0;
    for i in (2..end).rev() {
        let segment = bit_offset >> 4;
        let c = u32::from(value[i]);
        let digit = if c <= 57 { c - 48 } else { 10 + c - if c <= 70 { 65 } else { 97 } };
        let shifted = digit << (bit_offset & 15);
        segments[segment] |= shifted as u16;
        let residual = shifted >> 16;
        if residual != 0 {
            segments[segment + 1] |= residual as u16;
        }
        bit_offset += log2_base;
    }
    let mut decimal = Vec::new();
    let mut first_nonzero = segments.len() as isize - 1;
    let mut remaining = true;
    while remaining {
        let mut mod10 = 0u32;
        remaining = false;
        let mut segment = first_nonzero;
        while segment >= 0 {
            let new_segment = (mod10 << 16) | u32::from(segments[segment as usize]);
            let segment_value = new_segment / 10;
            segments[segment as usize] = segment_value as u16;
            mod10 = new_segment - segment_value * 10;
            if segment_value != 0 && !remaining {
                first_nonzero = segment;
                remaining = true;
            }
            segment -= 1;
        }
        decimal.push(char::from_digit(mod10, 10).unwrap_or('0'));
    }
    decimal.iter().rev().collect()
}
