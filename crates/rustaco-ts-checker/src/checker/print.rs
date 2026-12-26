//! `typeToString`: TypeScript builds a syntax node for the type and prints it. This builds the text,
//! keeping how tightly each piece binds so that the parentheses come out where the printer puts
//! them, and truncates as the node builder does.

use std::collections::{HashMap, HashSet};

use rustaco_ts_syntax::chars::is_identifier_text;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::number_to_string;
use rustaco_ts_syntax::schema::F;

mod reuse;

use super::data::*;
use super::declared::utf16;
use super::properties::is_numeric_literal_name;
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, element_flags as ef, modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf,
    type_format_flags as tff,
};

/// The node builder's flags that matter here.
mod flags {
    pub const NO_TRUNCATION: u32 = 1;
    pub const WRITE_ARRAY_AS_GENERIC_TYPE: u32 = 2;
    pub const USE_FULLY_QUALIFIED_TYPE: u32 = 64;
}

const MAXIMUM_TRUNCATION_LENGTH: usize = 160;
const NO_TRUNCATION_MAXIMUM_TRUNCATION_LENGTH: usize = 1_000_000;

/// What a printed type node is, for the parentheses around it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shape {
    Atom,
    Query,
    Infer,
    Operator,
    Union,
    Intersection,
    Function,
    Conditional,
}

#[derive(Clone)]
struct Printed {
    shape: Shape,
    text: Vec<u16>,
    /// The symbol behind a type name without type arguments, to tell apart two of one name.
    named: Option<(SymbolId, TypeId)>,
}

impl Printed {
    fn atom(text: Vec<u16>) -> Printed {
        Printed { shape: Shape::Atom, text, named: None }
    }

    fn word(word: &str) -> Printed {
        Printed::atom(utf16(word))
    }

    fn of(shape: Shape, text: Vec<u16>) -> Printed {
        Printed { shape, text, named: None }
    }

    fn wrapped(self, needed: bool) -> Vec<u16> {
        if !needed {
            return self.text;
        }
        let mut text = vec![u16::from(b'(')];
        text.extend(self.text);
        text.push(u16::from(b')'));
        text
    }

    /// As the element of an array, the object of an indexed access or an optional element.
    fn postfix_operand(self) -> Vec<u16> {
        let needed = self.shape != Shape::Atom;
        self.wrapped(needed)
    }

    /// As the operand of `keyof`, `readonly` or `unique`.
    fn operator_operand(self) -> Vec<u16> {
        let needed = matches!(self.shape, Shape::Union | Shape::Intersection | Shape::Function | Shape::Conditional);
        self.wrapped(needed)
    }

    fn union_member(self) -> Vec<u16> {
        let needed = matches!(self.shape, Shape::Function | Shape::Conditional);
        self.wrapped(needed)
    }

    fn intersection_member(self) -> Vec<u16> {
        let needed = matches!(self.shape, Shape::Union | Shape::Function | Shape::Conditional);
        self.wrapped(needed)
    }
}

struct Builder {
    flags: u32,
    length: usize,
    truncating: bool,
    visited: HashSet<TypeId>,
    depth: HashMap<(u8, u32), u32>,
    /// The `infer` parameters of the conditional type whose `extends` type is being written.
    infer_parameters: Vec<TypeId>,
    /// The mapper of the instantiated signature being written.
    mapper: MapperId,
    /// Where the text is shown, when that is somewhere in a file.
    enclosing: Node,
}

fn join(parts: Vec<Vec<u16>>, separator: &str) -> Vec<u16> {
    let separator = utf16(separator);
    let mut text = Vec::new();
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            text.extend_from_slice(&separator);
        }
        text.extend(part);
    }
    text
}

fn concat(parts: &[&[u16]]) -> Vec<u16> {
    let mut text = Vec::new();
    for part in parts {
        text.extend_from_slice(part);
    }
    text
}

/// A string literal as the printer writes it without escaping what is not ASCII.
fn quoted(value: &[u16], quote: u16) -> Vec<u16> {
    let mut text = vec![quote];
    for (i, &c) in value.iter().enumerate() {
        match c {
            9 => text.extend(utf16("\\t")),
            11 => text.extend(utf16("\\v")),
            12 => text.extend(utf16("\\f")),
            8 => text.extend(utf16("\\b")),
            13 => text.extend(utf16("\\r")),
            10 => text.extend(utf16("\\n")),
            92 => text.extend(utf16("\\\\")),
            0 => {
                let digit = value.get(i + 1).is_some_and(|&n| (48..=57).contains(&n));
                text.extend(utf16(if digit { "\\x00" } else { "\\0" }));
            }
            0x2028 | 0x2029 | 0x85 => text.extend(utf16(&format!("\\u{c:04X}"))),
            c if c < 32 => text.extend(utf16(&format!("\\u{c:04X}"))),
            c if c == quote => {
                text.push(92);
                text.push(c);
            }
            c => text.push(c),
        }
    }
    text.push(quote);
    text
}

impl<'p> Checker<'p> {
    pub(crate) fn type_to_string(&mut self, t: TypeId) -> Vec<u16> {
        self.type_to_string_ex(t, Node::NONE, 0)
    }

    pub(crate) fn type_to_string_ex(&mut self, t: TypeId, _enclosing: Node, format: u32) -> Vec<u16> {
        let format = if format == 0 { tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE | tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE } else { format };
        if t == self.intrinsics.unresolved {
            // The one type TypeScript writes with its comment.
            return utf16("/*unresolved*/ any");
        }
        let no_truncation = self.program.options.no_error_truncation || format & flags::NO_TRUNCATION != 0;
        let mut builder = Builder {
            flags: format | if no_truncation { flags::NO_TRUNCATION } else { 0 },
            length: 0,
            truncating: false,
            visited: HashSet::new(),
            depth: HashMap::new(),
            infer_parameters: Vec::new(),
            mapper: 0,
            enclosing: Node::NONE,
        };
        let mut text = self.print_type(t, &mut builder).text;
        let limit = 2 * if no_truncation { NO_TRUNCATION_MAXIMUM_TRUNCATION_LENGTH } else { MAXIMUM_TRUNCATION_LENGTH };
        if text.len() >= limit {
            text.truncate(limit - 3);
            text.extend(utf16("..."));
        }
        text
    }

    /// `signatureToString` of a call signature, or of a construct signature.
    pub(crate) fn signature_to_string(&mut self, signature: SignatureId, construct: bool) -> Vec<u16> {
        let mut builder = Builder {
            flags: tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE | tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE,
            length: 0,
            truncating: false,
            visited: HashSet::new(),
            depth: HashMap::new(),
            infer_parameters: Vec::new(),
            mapper: 0,
            enclosing: Node::NONE,
        };
        let shape = if construct { SignatureShape::Construct } else { SignatureShape::Call };
        let mut text = self.print_signature(signature, shape, &mut builder).text;
        if text.last() == Some(&u16::from(b';')) {
            text.pop();
        }
        text
    }

    fn truncation_reached(&mut self, builder: &mut Builder) -> bool {
        if !builder.truncating {
            let limit = if builder.flags & flags::NO_TRUNCATION != 0 {
                NO_TRUNCATION_MAXIMUM_TRUNCATION_LENGTH
            } else {
                MAXIMUM_TRUNCATION_LENGTH
            };
            builder.truncating = builder.length > limit;
        }
        builder.truncating
    }

    fn elided(&mut self, builder: &mut Builder) -> Printed {
        builder.length += 3;
        Printed::word("...")
    }

    fn print_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let saved = builder.flags;
        let printed = self.print_type_worker(t, builder);
        builder.flags = saved;
        printed
    }

    fn print_type_worker(&mut self, mut t: TypeId, builder: &mut Builder) -> Printed {
        if builder.flags & tff::NO_TYPE_REDUCTION == 0 {
            t = self.get_reduced_type(t);
        }
        let type_flags = self.flags(t);
        let keyword = |builder: &mut Builder, word: &str, length: usize| {
            builder.length += length;
            Printed::word(word)
        };
        if type_flags & tf::ANY != 0 {
            if let Some(alias) = self.ty(t).alias.clone() {
                let arguments = self.print_types(alias.type_arguments.as_deref().unwrap_or(&[]), builder, false);
                return Printed::atom(self.entity_name_with_arguments(alias.symbol, arguments));
            }
            return keyword(builder, if t == self.intrinsics.intrinsic_marker { "intrinsic" } else { "any" }, 3);
        }
        if type_flags & tf::UNKNOWN != 0 {
            return Printed::word("unknown");
        }
        if type_flags & tf::STRING != 0 {
            return keyword(builder, "string", 6);
        }
        if type_flags & tf::NUMBER != 0 {
            return keyword(builder, "number", 6);
        }
        if type_flags & tf::BIG_INT != 0 {
            return keyword(builder, "bigint", 6);
        }
        if type_flags & tf::BOOLEAN != 0 && self.ty(t).alias.is_none() {
            return keyword(builder, "boolean", 7);
        }
        if type_flags & tf::ENUM_LIKE != 0 {
            let symbol = self.ty(t).symbol;
            if self.symbol(symbol).flags & sf::ENUM_MEMBER != 0 {
                let parent = self.get_parent_of_symbol(symbol);
                let parent_name = self.print_symbol(parent, builder, sf::TYPE, None);
                if self.get_declared_type_of_symbol(parent) == t {
                    return parent_name;
                }
                let member = self.symbol_name(symbol);
                if is_identifier_text(&member, 1) {
                    return Printed::atom(concat(&[&parent_name.text, &utf16("."), &member]));
                }
                let query = concat(&[&utf16("(typeof "), &parent_name.text, &utf16(")")]);
                return Printed::atom(concat(&[&query, &utf16("["), &quoted(&member, 34), &utf16("]")]));
            }
            return self.print_symbol(symbol, builder, sf::TYPE, None);
        }
        if type_flags & (tf::STRING_LITERAL | tf::NUMBER_LITERAL | tf::BIG_INT_LITERAL) != 0 {
            let value = match &self.ty(t).data {
                TypeData::Literal { value, .. } => value.clone(),
                _ => unreachable!("a literal type without a value"),
            };
            let text = match value {
                LiteralValue::String(atom) => {
                    let value = self.atoms.get(atom).to_vec();
                    builder.length += value.len() + 2;
                    quoted(&value, 34)
                }
                LiteralValue::Number(number) => {
                    let text = number_to_string(number);
                    builder.length += text.len();
                    text
                }
                LiteralValue::BigInt(negative, atom) => {
                    let mut text = if negative { utf16("-") } else { Vec::new() };
                    text.extend_from_slice(self.atoms.get(atom));
                    text.push(u16::from(b'n'));
                    builder.length += text.len();
                    text
                }
            };
            return Printed::atom(text);
        }
        if type_flags & tf::BOOLEAN_LITERAL != 0 {
            let value = t == self.intrinsics.true_ || t == self.intrinsics.regular_true;
            let word = if value { "true" } else { "false" };
            return keyword(builder, word, word.len());
        }
        if type_flags & tf::UNIQUE_ES_SYMBOL != 0 {
            if builder.flags & tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE == 0 {
                let symbol = self.ty(t).symbol;
                if self.is_global_value(symbol) {
                    builder.length += 6;
                    return self.print_symbol(symbol, builder, sf::VALUE, None);
                }
            }
            builder.length += 13;
            return Printed::of(Shape::Operator, utf16("unique symbol"));
        }
        if type_flags & tf::VOID != 0 {
            return keyword(builder, "void", 4);
        }
        if type_flags & tf::UNDEFINED != 0 {
            return keyword(builder, "undefined", 9);
        }
        if type_flags & tf::NULL != 0 {
            return keyword(builder, "null", 4);
        }
        if type_flags & tf::NEVER != 0 {
            return keyword(builder, "never", 5);
        }
        if type_flags & tf::ES_SYMBOL != 0 {
            return keyword(builder, "symbol", 6);
        }
        if type_flags & tf::NON_PRIMITIVE != 0 {
            return keyword(builder, "object", 6);
        }
        if type_flags & tf::TYPE_PARAMETER != 0 && self.type_parameter(t).is_this_type {
            return keyword(builder, "this", 4);
        }
        if type_flags & tf::TYPE_PARAMETER != 0 && builder.infer_parameters.contains(&t) {
            return self.print_infer_type(t, builder);
        }
        if let Some(alias) = self.ty(t).alias.clone() {
            let arguments = self.print_types(alias.type_arguments.as_deref().unwrap_or(&[]), builder, false);
            if arguments.len() == 1 && self.ty(self.global_array_type).symbol == alias.symbol {
                let element = arguments.into_iter().next().expect("one argument").postfix_operand();
                return Printed::atom(concat(&[&element, &utf16("[]")]));
            }
            let arguments = (!arguments.is_empty()).then_some(arguments);
            return self.print_symbol(alias.symbol, builder, sf::TYPE, arguments);
        }
        let object_flags_ = self.object_flags(t);
        if object_flags_ & of::REFERENCE != 0 {
            if self.object(t).node.is_some() {
                return self.visit_and_transform(t, builder, |c, t, b| c.print_type_reference(t, b));
            }
            return self.print_type_reference(t, builder);
        }
        if type_flags & tf::TYPE_PARAMETER != 0 || object_flags_ & of::CLASS_OR_INTERFACE != 0 {
            let symbol = self.ty(t).symbol;
            if symbol != 0 {
                let mut printed = self.print_symbol(symbol, builder, sf::TYPE, None);
                if type_flags & tf::TYPE_PARAMETER != 0 {
                    if let Some((_, named)) = &mut printed.named {
                        *named = t;
                    }
                }
                return printed;
            }
            let lower = t == self.intrinsics.marker_sub_for_check;
            if (lower || t == self.intrinsics.marker_super_for_check) && self.variance_type_parameter != 0 {
                let symbol = self.ty(self.variance_type_parameter).symbol;
                let mut text = utf16(if lower { "sub-" } else { "super-" });
                text.extend(self.symbol_name(symbol));
                builder.length += text.len();
                return Printed::atom(text);
            }
            return Printed::word("?");
        }
        if type_flags & tf::UNION != 0 {
            let origin = match &self.ty(t).data {
                TypeData::Union(u) => u.origin,
                _ => 0,
            };
            if origin != 0 {
                t = origin;
            }
        }
        let type_flags = self.flags(t);
        if type_flags & tf::UNION_OR_INTERSECTION != 0 {
            let types = if type_flags & tf::UNION != 0 { self.format_union_types(&self.types_of(t)) } else { self.types_of(t) };
            if types.len() == 1 {
                return self.print_type(types[0], builder);
            }
            let printed = self.print_types(&types, builder, true);
            return if type_flags & tf::UNION != 0 {
                Printed::of(Shape::Union, join(printed.into_iter().map(Printed::union_member).collect(), " | "))
            } else {
                Printed::of(Shape::Intersection, join(printed.into_iter().map(Printed::intersection_member).collect(), " & "))
            };
        }
        let object_flags_ = self.object_flags(t);
        if object_flags_ & (of::ANONYMOUS | of::MAPPED) != 0 {
            return self.print_anonymous_type(t, builder);
        }
        if type_flags & tf::INDEX != 0 {
            let target = match self.ty(t).data {
                TypeData::Index { type_, .. } => type_,
                _ => 0,
            };
            builder.length += 6;
            let operand = self.print_type(target, builder).operator_operand();
            return Printed::of(Shape::Operator, concat(&[&utf16("keyof "), &operand]));
        }
        if type_flags & tf::TEMPLATE_LITERAL != 0 {
            let (texts, types) = match &self.ty(t).data {
                TypeData::TemplateLiteral { texts, types } => (texts.clone(), types.clone()),
                _ => unreachable!("a template literal type without spans"),
            };
            let mut text = utf16("`");
            text.extend(self.template_text(texts[0]));
            for (i, &span) in types.iter().enumerate() {
                text.extend(utf16("${"));
                text.extend(self.print_type(span, builder).text);
                text.push(u16::from(b'}'));
                text.extend(self.template_text(texts[i + 1]));
            }
            text.push(u16::from(b'`'));
            builder.length += 2;
            return Printed::atom(text);
        }
        if type_flags & tf::STRING_MAPPING != 0 {
            let target = match self.ty(t).data {
                TypeData::StringMapping { type_ } => type_,
                _ => 0,
            };
            let symbol = self.ty(t).symbol;
            let argument = self.print_type(target, builder);
            return self.print_symbol(symbol, builder, sf::TYPE, Some(vec![argument]));
        }
        if type_flags & tf::INDEXED_ACCESS != 0 {
            let (object, index) = match self.ty(t).data {
                TypeData::IndexedAccess { object_type, index_type, .. } => (object_type, index_type),
                _ => (0, 0),
            };
            let object = self.print_type(object, builder).postfix_operand();
            let index = self.print_type(index, builder).text;
            builder.length += 2;
            return Printed::atom(concat(&[&object, &utf16("["), &index, &utf16("]")]));
        }
        if type_flags & tf::CONDITIONAL != 0 {
            return self.visit_and_transform(t, builder, |c, t, b| c.print_conditional_type(t, b));
        }
        if type_flags & tf::SUBSTITUTION != 0 {
            return self.print_substitution_type(t, builder);
        }
        self.unported("printing this type")
    }

    fn template_text(&self, atom: rustaco_ts_syntax::ast::Atom) -> Vec<u16> {
        let text = self.atoms.get(atom);
        let mut escaped = quoted(text, 96);
        escaped.pop();
        escaped.remove(0);
        escaped
    }

    fn format_union_types(&mut self, types: &[TypeId]) -> Vec<TypeId> {
        let mut result = Vec::new();
        let mut all = 0;
        let mut i = 0;
        while i < types.len() {
            let t = types[i];
            let type_flags = self.flags(t);
            all |= type_flags;
            if type_flags & tf::NULLABLE == 0 {
                if type_flags & (tf::BOOLEAN_LITERAL | tf::ENUM_LIKE) != 0 {
                    let base = if type_flags & tf::BOOLEAN_LITERAL != 0 {
                        self.intrinsics.boolean
                    } else {
                        self.get_base_type_of_enum_like_type(t)
                    };
                    if self.flags(base) & tf::UNION != 0 {
                        let members = self.types_of(base);
                        let count = members.len();
                        if i + count <= types.len()
                            && self.get_regular_type_of_literal_type(types[i + count - 1])
                                == self.get_regular_type_of_literal_type(members[count - 1])
                        {
                            result.push(base);
                            i += count;
                            continue;
                        }
                    }
                }
                result.push(t);
            }
            i += 1;
        }
        if all & tf::NULL != 0 {
            result.push(self.intrinsics.null);
        }
        if all & tf::UNDEFINED != 0 {
            result.push(self.intrinsics.undefined);
        }
        result
    }

    fn print_types(&mut self, types: &[TypeId], builder: &mut Builder, bare_list: bool) -> Vec<Printed> {
        if types.is_empty() {
            return Vec::new();
        }
        if self.truncation_reached(builder) {
            if !bare_list {
                return vec![Printed::word("...")];
            } else if types.len() > 2 {
                let first = self.print_type(types[0], builder);
                let more = Printed::word(&format!("... {} more ...", types.len() - 2));
                let last = self.print_type(types[types.len() - 1], builder);
                return vec![first, more, last];
            }
        }
        let mut result: Vec<Printed> = Vec::new();
        let mut sources: Vec<TypeId> = Vec::new();
        for (i, &t) in types.iter().enumerate() {
            if self.truncation_reached(builder) && i + 3 < types.len() - 1 {
                result.push(Printed::word(&format!("... {} more ...", types.len() - (i + 1))));
                sources.push(0);
                result.push(self.print_type(types[types.len() - 1], builder));
                sources.push(types[types.len() - 1]);
                break;
            }
            builder.length += 2;
            result.push(self.print_type(t, builder));
            sources.push(t);
        }
        if builder.flags & flags::USE_FULLY_QUALIFIED_TYPE == 0 {
            // Two different types printed by the same name are printed again, fully qualified.
            let collides = |a: &Printed, b: &Printed| a.named.is_some() && b.named.is_some() && a.text == b.text && a.named != b.named;
            let repeat: Vec<usize> =
                (0..result.len()).filter(|&i| (0..result.len()).any(|j| collides(&result[i], &result[j]))).collect();
            if !repeat.is_empty() {
                let saved = builder.flags;
                builder.flags |= flags::USE_FULLY_QUALIFIED_TYPE;
                for i in repeat {
                    result[i] = self.print_type(sources[i], builder);
                }
                builder.flags = saved;
            }
        }
        result
    }

    fn visit_and_transform(
        &mut self,
        t: TypeId,
        builder: &mut Builder,
        transform: fn(&mut Checker<'p>, TypeId, &mut Builder) -> Printed,
    ) -> Printed {
        let object_flags_ = self.object_flags(t);
        let symbol = self.ty(t).symbol;
        let id = if object_flags_ & of::REFERENCE != 0 && self.object(t).node.is_some() {
            Some((1, self.object(t).node.id))
        } else if symbol != 0 {
            let constructor = object_flags_ & of::ANONYMOUS != 0 && self.symbol(symbol).flags & sf::CLASS != 0;
            Some((if constructor { 2 } else { 3 }, symbol))
        } else {
            None
        };
        let mut depth = 0;
        if let Some(id) = id {
            depth = builder.depth.get(&id).copied().unwrap_or(0);
            if depth > 10 {
                return self.elided(builder);
            }
            builder.depth.insert(id, depth + 1);
        }
        builder.visited.insert(t);
        let result = transform(self, t, builder);
        builder.visited.remove(&t);
        if let Some(id) = id {
            builder.depth.insert(id, depth);
        }
        result
    }

    fn print_type_reference(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let mut arguments = self.get_type_arguments(t).to_vec();
        let target = self.object(t).target;
        if target == self.global_array_type || target == self.global_readonly_array_type {
            if builder.flags & flags::WRITE_ARRAY_AS_GENERIC_TYPE != 0 {
                let argument = self.print_type(arguments[0], builder).text;
                let name = if target == self.global_array_type { "Array" } else { "ReadonlyArray" };
                return Printed::atom(concat(&[&utf16(name), &utf16("<"), &argument, &utf16(">")]));
            }
            let element = self.print_type(arguments[0], builder).postfix_operand();
            let array = concat(&[&element, &utf16("[]")]);
            return if target == self.global_array_type {
                Printed::atom(array)
            } else {
                Printed::of(Shape::Operator, concat(&[&utf16("readonly "), &array]))
            };
        }
        if self.object_flags(target) & of::TUPLE != 0 {
            return self.print_tuple(t, target, arguments, builder);
        }
        let outer: Vec<TypeId> = self.object(target).outer_type_parameters.as_ref().map(|p| p.to_vec()).unwrap_or_default();
        let mut i = 0;
        let mut prefix: Option<Vec<u16>> = None;
        while i < outer.len() {
            let start = i;
            let parent = self.parent_symbol_of_type_parameter(outer[i]);
            loop {
                i += 1;
                if !(i < outer.len() && self.parent_symbol_of_type_parameter(outer[i]) == parent) {
                    break;
                }
            }
            if outer[start..i] != arguments[start..i] {
                let slice = self.print_types(&arguments[start..i], builder, false);
                let reference = self.print_symbol(parent, builder, sf::TYPE, Some(slice)).text;
                prefix = Some(match prefix {
                    None => reference,
                    Some(prefix) => concat(&[&prefix, &utf16("."), &reference]),
                });
            }
        }
        let mut printed_arguments = None;
        if !arguments.is_empty() {
            let mut count = 0;
            if let Some(parameters) = self.object(target).type_parameters.clone() {
                count = parameters.len().min(arguments.len());
                // Defaulted arguments of the iterables are left out.
                let symbol = self.ty(t).symbol;
                let iterable = symbol != 0
                    && ["Iterable", "IterableIterator", "AsyncIterable", "AsyncIterableIterator"]
                        .iter()
                        .any(|name| self.is_global_type_symbol(symbol, name));
                if iterable {
                    while count > 0 {
                        let default = self.get_default_from_type_parameter(parameters[count - 1]);
                        if default == 0 || !self.is_type_identical_to(arguments[count - 1], default) {
                            break;
                        }
                        count -= 1;
                    }
                }
            }
            let slice = self.print_types(&arguments[i.min(count)..count], builder, false);
            if !slice.is_empty() {
                printed_arguments = Some(slice);
            }
        }
        arguments.clear();
        let symbol = self.ty(t).symbol;
        let reference = self.print_symbol(symbol, builder, sf::TYPE, printed_arguments);
        match prefix {
            None => reference,
            Some(prefix) => Printed::atom(concat(&[&prefix, &utf16("."), &reference.text])),
        }
    }

    fn is_global_type_symbol(&mut self, symbol: SymbolId, name: &str) -> bool {
        let atom = self.atom(name);
        let globals = self.globals;
        let found = self.table_get(globals, atom);
        found != 0 && self.get_merged_symbol(found) == symbol
    }

    fn parent_symbol_of_type_parameter(&mut self, t: TypeId) -> SymbolId {
        let symbol = self.ty(t).symbol;
        let declaration = self.symbol(symbol).declarations.first().copied();
        match declaration {
            Some(declaration) => {
                let parent = self.parent(declaration);
                self.node_symbol(parent)
            }
            None => 0,
        }
    }

    fn print_tuple(&mut self, t: TypeId, target: TypeId, mut arguments: Vec<TypeId>, builder: &mut Builder) -> Printed {
        let element_flags = self.tuple_element_flags(t);
        for i in 0..arguments.len().min(element_flags.len()) {
            arguments[i] = self.remove_missing_type(arguments[i], element_flags[i] & ef::OPTIONAL != 0);
        }
        let readonly = self.object(target).readonly;
        let arity = self.get_type_reference_arity(t).min(arguments.len());
        let mut elements = Vec::new();
        if arity > 0 {
            let printed = self.print_types(&arguments[..arity], builder, false);
            let labels = self.object(target).labeled_element_declarations.clone();
            for (i, node) in printed.into_iter().enumerate() {
                let flags_ = element_flags.get(i).copied().unwrap_or(ef::REQUIRED);
                let label = labels.as_ref().and_then(|l| l.get(i).copied()).filter(|l| l.is_some());
                elements.push(match label {
                    Some(declaration) => {
                        let name = self.tuple_element_label_text(declaration);
                        let dots = if flags_ & ef::VARIABLE != 0 { "..." } else { "" };
                        let question = if flags_ & ef::OPTIONAL != 0 { "?" } else { "" };
                        let type_text = if flags_ & ef::REST != 0 {
                            concat(&[&node.postfix_operand(), &utf16("[]")])
                        } else {
                            node.text
                        };
                        concat(&[&utf16(dots), &name, &utf16(question), &utf16(": "), &type_text])
                    }
                    None if flags_ & ef::VARIABLE != 0 => {
                        let type_text = if flags_ & ef::REST != 0 {
                            concat(&[&node.postfix_operand(), &utf16("[]")])
                        } else {
                            node.text
                        };
                        concat(&[&utf16("..."), &type_text])
                    }
                    None if flags_ & ef::OPTIONAL != 0 => concat(&[&node.postfix_operand(), &utf16("?")]),
                    None => node.text,
                });
            }
        }
        let tuple = concat(&[&utf16("["), &join(elements, ", "), &utf16("]")]);
        if readonly {
            Printed::of(Shape::Operator, concat(&[&utf16("readonly "), &tuple]))
        } else {
            Printed::atom(tuple)
        }
    }

    fn tuple_element_label_text(&mut self, declaration: Node) -> Vec<u16> {
        let name = self.name(declaration);
        if matches!(self.kind(name), k::IDENTIFIER) {
            self.text_u16(name).to_vec()
        } else {
            self.unported("tuple labels from binding patterns")
        }
    }

    // Anonymous object types.

    fn print_anonymous_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let symbol = self.ty(t).symbol;
        if symbol == 0 {
            return self.print_object_type(t, builder);
        }
        if self.object_flags(t) & of::INSTANTIATION_EXPRESSION_TYPE != 0 {
            if builder.visited.contains(&t) {
                return self.elided(builder);
            }
            return self.visit_and_transform(t, builder, |c, t, b| c.print_object_type(t, b));
        }
        let instance = self.is_class_instance_side(t);
        let meaning = if instance { sf::TYPE } else { sf::VALUE };
        let flags_ = self.symbol(symbol).flags;
        let as_name = flags_ & sf::CLASS != 0 && self.get_base_type_variable_of_class(symbol) == 0
            || flags_ & (sf::ENUM | sf::VALUE_MODULE) != 0
            || self.writes_type_of_function_symbol(t, symbol, builder);
        if as_name {
            return self.print_symbol(symbol, builder, meaning, None);
        }
        if builder.visited.contains(&t) {
            let alias = self.type_alias_of_type_literal(t);
            if alias != 0 {
                return self.print_symbol(alias, builder, sf::TYPE, None);
            }
            return self.elided(builder);
        }
        self.visit_and_transform(t, builder, |c, t, b| c.print_object_type(t, b))
    }

    fn is_class_instance_side(&mut self, t: TypeId) -> bool {
        let symbol = self.ty(t).symbol;
        symbol != 0
            && self.symbol(symbol).flags & sf::CLASS != 0
            && (t == self.get_declared_type_of_symbol(symbol)
                || self.flags(t) & tf::OBJECT != 0 && self.object_flags(t) & of::IS_CLASS_INSTANCE_CLONE != 0)
    }

    fn writes_type_of_function_symbol(&mut self, t: TypeId, symbol: SymbolId, builder: &Builder) -> bool {
        let flags_ = self.symbol(symbol).flags;
        let declarations = self.symbol(symbol).declarations.clone();
        let static_method = flags_ & sf::METHOD != 0 && declarations.iter().any(|&d| self.has_modifier(d, mf::STATIC));
        let non_local = flags_ & sf::FUNCTION != 0
            && (self.symbol(symbol).parent != 0
                || declarations.iter().any(|&d| matches!(self.kind(self.parent(d)), k::SOURCE_FILE | k::MODULE_BLOCK)));
        // Only a function that refers to itself is written by name.
        (static_method || non_local) && builder.visited.contains(&t)
    }

    fn type_alias_of_type_literal(&mut self, t: TypeId) -> SymbolId {
        let symbol = self.ty(t).symbol;
        if symbol == 0 || self.symbol(symbol).flags & sf::TYPE_LITERAL == 0 {
            return 0;
        }
        let Some(&declaration) = self.symbol(symbol).declarations.first() else {
            return 0;
        };
        let mut node = self.parent(declaration);
        while self.kind(node) == k::PARENTHESIZED_TYPE {
            node = self.parent(node);
        }
        if self.kind(node) == k::TYPE_ALIAS_DECLARATION {
            self.get_symbol_of_declaration(node)
        } else {
            0
        }
    }

    fn print_object_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        if self.is_generic_mapped_type(t) {
            return self.print_mapped_type(t, builder);
        }
        let resolved = self.resolve_structured_type_members(t);
        if resolved.properties.is_empty() && resolved.index_infos.is_empty() {
            if resolved.call_signatures.is_empty() && resolved.construct_signatures.is_empty() {
                builder.length += 2;
                return Printed::word("{}");
            }
            if resolved.call_signatures.len() == 1 && resolved.construct_signatures.is_empty() {
                return self.print_signature(resolved.call_signatures[0], SignatureShape::FunctionType, builder);
            }
            if resolved.construct_signatures.len() == 1 && resolved.call_signatures.is_empty() {
                return self.print_signature(resolved.construct_signatures[0], SignatureShape::ConstructorType, builder);
            }
        }
        if resolved.construct_signatures.iter().any(|&s| self.signatures[s as usize].flags & 4 != 0) {
            self.unported("printing abstract construct signatures");
        }
        let saved = builder.flags;
        builder.flags |= 1 << 22;
        let members = self.print_members(t, builder);
        builder.flags = saved;
        builder.length += 2;
        if members.is_empty() {
            return Printed::word("{}");
        }
        let mut text = utf16("{ ");
        text.extend(join(members, " "));
        text.extend(utf16(" }"));
        Printed::atom(text)
    }

    fn print_members(&mut self, t: TypeId, builder: &mut Builder) -> Vec<Vec<u16>> {
        if self.truncation_reached(builder) {
            return vec![utf16("...;")];
        }
        let resolved = self.resolve_structured_type_members(t);
        let mut members = Vec::new();
        for &signature in resolved.call_signatures.iter() {
            let printed = self.print_signature(signature, SignatureShape::Call, builder);
            members.push(printed.text);
        }
        for &signature in resolved.construct_signatures.iter() {
            if self.signatures[signature as usize].flags & 4 != 0 {
                continue;
            }
            let printed = self.print_signature(signature, SignatureShape::Construct, builder);
            members.push(printed.text);
        }
        for &info in resolved.index_infos.iter() {
            let elided = self.object_flags(t) & of::REVERSE_MAPPED != 0;
            members.push(self.print_index_signature(info, builder, elided));
        }
        let properties = resolved.properties.clone();
        for (index, &property) in properties.iter().enumerate() {
            let i = index + 1;
            if self.truncation_reached(builder) && i + 2 < properties.len() - 1 {
                members.push(utf16(&format!("... {} more ...;", properties.len() - i)));
                self.print_property(properties[properties.len() - 1], builder, &mut members);
                break;
            }
            self.print_property(property, builder, &mut members);
        }
        members
    }

    fn print_index_signature(&mut self, info: IndexInfoId, builder: &mut Builder, elided: bool) -> Vec<u16> {
        let IndexInfo { key_type, type_, is_readonly, declaration, components } = self.index_infos[info as usize];
        if components != 0 {
            self.unported("printing index signatures from computed names");
        }
        let name = if declaration.is_some() {
            match self.elements(declaration, F::Parameters).first().copied() {
                Some(parameter) => {
                    let name = self.name(parameter);
                    self.declaration_name_to_string(name)
                }
                None => utf16("x"),
            }
        } else {
            utf16("x")
        };
        let key = self.print_type(key_type, builder).text;
        let value = if elided { self.elided(builder).text } else { self.print_type(type_, builder).text };
        builder.length += name.len() + 4;
        let readonly = if is_readonly { "readonly " } else { "" };
        concat(&[&utf16(readonly), &utf16("["), &name, &utf16(": "), &key, &utf16("]: "), &value, &utf16(";")])
    }

    fn print_property(&mut self, property: SymbolId, builder: &mut Builder, members: &mut Vec<Vec<u16>>) {
        if self.get_check_flags(property) & cf::REVERSE_MAPPED != 0 {
            self.unported("printing reverse mapped properties");
        }
        let property_type = self.get_non_missing_type_of_symbol(property);
        let name = self.print_property_name(property);
        builder.length += self.symbol_name(property).len() + 1;
        let flags_ = self.symbol(property).flags;
        if flags_ & sf::ACCESSOR != 0 {
            let write_type = self.get_write_type_of_symbol(property);
            if !self.is_error_type(property_type) && !self.is_error_type(write_type) {
                let parent = self.symbol(property).parent;
                let property_declaration = self.get_declaration_of_kind(property, k::PROPERTY_DECLARATION);
                let in_class = parent != 0 && self.symbol(parent).flags & sf::CLASS != 0;
                if property_type != write_type || in_class && property_declaration.is_none() {
                    let mapper = self.links(property).mapper;
                    let getter = self.get_declaration_of_kind(property, k::GET_ACCESSOR);
                    if getter.is_some() {
                        let mut signature = self.get_signature_from_declaration(getter);
                        if mapper != 0 {
                            signature = self.instantiate_signature(signature, mapper, false);
                        }
                        let printed = self.print_signature(signature, SignatureShape::Get(name.clone()), builder);
                        members.push(printed.text);
                    }
                    let setter = self.get_declaration_of_kind(property, k::SET_ACCESSOR);
                    if setter.is_some() {
                        let mut signature = self.get_signature_from_declaration(setter);
                        if mapper != 0 {
                            signature = self.instantiate_signature(signature, mapper, false);
                        }
                        let printed = self.print_signature(signature, SignatureShape::Set(name.clone()), builder);
                        members.push(printed.text);
                    }
                    return;
                }
                if in_class && property_declaration.is_some() && self.has_modifier(property_declaration, mf::ACCESSOR) {
                    let type_text = self.print_type(property_type, builder).text;
                    members.push(concat(&[&utf16("get "), &name, &utf16("(): "), &type_text, &utf16(";")]));
                    let write_text = self.print_type(write_type, builder).text;
                    members.push(concat(&[&utf16("set "), &name, &utf16("(arg: "), &write_text, &utf16(");")]));
                    return;
                }
            }
        }
        let optional = if flags_ & sf::OPTIONAL != 0 { "?" } else { "" };
        if flags_ & (sf::FUNCTION | sf::METHOD) != 0
            && self.get_properties_of_object_type(property_type).is_empty()
            && !self.is_readonly_symbol(property)
        {
            let called = self.filter_type(property_type, |c, t| c.flags(t) & tf::UNDEFINED == 0);
            let signatures = self.get_signatures_of_type(called, false);
            for &signature in signatures.iter() {
                let printed = self.print_signature(signature, SignatureShape::Method(concat(&[&name, &utf16(optional)])), builder);
                members.push(printed.text);
            }
            if !signatures.is_empty() || optional.is_empty() {
                return;
            }
        }
        let type_text = if property_type != 0 { self.print_type(property_type, builder).text } else { utf16("any") };
        let readonly = self.is_readonly_symbol(property);
        if readonly {
            builder.length += 9;
        }
        let readonly = if readonly { "readonly " } else { "" };
        members.push(concat(&[&utf16(readonly), &name, &utf16(optional), &utf16(": "), &type_text, &utf16(";")]));
    }

    fn print_property_name(&mut self, property: SymbolId) -> Vec<u16> {
        let declarations = self.symbol(property).declarations.clone();
        if let Some(&first) = declarations.first() {
            let name = self.name_of_declaration(first);
            if name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER {
                return self.text_u16(name).to_vec();
            }
        }
        let mut string_named = !declarations.is_empty();
        let mut single_quote = !declarations.is_empty();
        for &declaration in &declarations {
            let name = self.name_of_declaration(declaration);
            let is_string = name.is_some()
                && match self.kind(name) {
                    k::COMPUTED_PROPERTY_NAME => {
                        let expression = self.expression(name);
                        let t = self.check_expression_cached(expression, 0);
                        self.flags(t) & tf::STRING_LIKE != 0
                    }
                    kind => kind == k::STRING_LITERAL,
                };
            string_named = string_named && is_string;
            single_quote = single_quote
                && name.is_some()
                && self.kind(name) == k::STRING_LITERAL
                && self.text_of_node(name).first() == Some(&39);
        }
        let is_method = self.symbol(property).flags & sf::METHOD != 0;
        let quote = if single_quote { 39 } else { 34 };
        let literal_or_identifier = |raw: &[u16]| -> Vec<u16> {
            let method_named_new = is_method && raw == utf16("new").as_slice();
            if !method_named_new && is_identifier_text(raw, 99) {
                raw.to_vec()
            } else if !string_named && !method_named_new && is_numeric_literal_name(raw) && raw.first() != Some(&45) {
                number_to_string(rustaco_ts_syntax::scanner::string_to_number(raw))
            } else {
                quoted(raw, quote)
            }
        };
        if let Some(name_type) = self.links(property).name_type {
            if self.flags(name_type) & (tf::STRING_LITERAL | tf::NUMBER_LITERAL) != 0 {
                let atom = self.get_property_name_from_type(name_type);
                let value = self.atoms.get(atom).to_vec();
                if !is_identifier_text(&value, 99) && (string_named || !is_numeric_literal_name(&value)) {
                    return quoted(&value, quote);
                }
                if is_numeric_literal_name(&value) && value.first() == Some(&45) {
                    return concat(&[&utf16("["), &value, &utf16("]")]);
                }
                return literal_or_identifier(&value);
            }
            if self.flags(name_type) & tf::UNIQUE_ES_SYMBOL != 0 {
                let symbol = self.ty(name_type).symbol;
                let expression = self.qualified_name(symbol);
                return concat(&[&utf16("["), &expression, &utf16("]")]);
            }
        }
        let raw = self.symbol_name(property);
        literal_or_identifier(&raw)
    }

    // Signatures.

    fn print_signature(&mut self, signature: SignatureId, shape: SignatureShape, builder: &mut Builder) -> Printed {
        let expanded = self.expanded_parameters(signature);
        builder.length += 3;
        let data_type_parameters = self.signatures[signature as usize].type_parameters.clone();
        let type_parameters = match data_type_parameters {
            Some(parameters) if !parameters.is_empty() => {
                let printed: Vec<Vec<u16>> = parameters.iter().map(|&p| self.print_type_parameter(p, builder)).collect();
                concat(&[&utf16("<"), &join(printed, ", "), &utf16(">")])
            }
            _ => Vec::new(),
        };
        let mut parameters: Vec<Vec<u16>> = expanded.into_iter().map(|p| self.print_parameter(p, builder)).collect();
        let this_parameter = self.signatures[signature as usize].this_parameter;
        if this_parameter != 0 {
            let printed = self.print_parameter(Parameter::Symbol(this_parameter), builder);
            parameters.insert(0, printed);
        }
        let parameters = concat(&[&utf16("("), &join(parameters, ", "), &utf16(")")]);
        let predicate = self.get_type_predicate_of_signature(signature);
        let result = match predicate {
            Some(predicate) => {
                let asserts = if matches!(predicate.kind, 2 | 3) { "asserts " } else { "" };
                let subject = if matches!(predicate.kind, 1 | 3) { self.atoms.get(predicate.parameter_name).to_vec() } else { utf16("this") };
                let mut text = concat(&[&utf16(asserts), &subject]);
                if let Some(t) = predicate.type_ {
                    text.extend(utf16(" is "));
                    text.extend(self.print_type(t, builder).text);
                }
                text
            }
            None => {
                let returned = self.get_return_type_of_signature(signature);
                self.print_type(returned, builder).text
            }
        };
        let head = concat(&[&type_parameters, &parameters]);
        let colon = utf16(": ");
        let arrow = utf16(" => ");
        let semicolon = utf16(";");
        match shape {
            SignatureShape::FunctionType => Printed::of(Shape::Function, concat(&[&head, &arrow, &result])),
            SignatureShape::ConstructorType => {
                let abstract_ = if self.signatures[signature as usize].flags & 4 != 0 { "abstract " } else { "" };
                Printed::of(Shape::Function, concat(&[&utf16(abstract_), &utf16("new "), &head, &arrow, &result]))
            }
            SignatureShape::Call => Printed::atom(concat(&[&head, &colon, &result, &semicolon])),
            SignatureShape::Construct => Printed::atom(concat(&[&utf16("new "), &head, &colon, &result, &semicolon])),
            SignatureShape::Method(name) => Printed::atom(concat(&[&name, &head, &colon, &result, &semicolon])),
            SignatureShape::Get(name) => Printed::atom(concat(&[&utf16("get "), &name, &head, &colon, &result, &semicolon])),
            SignatureShape::Set(name) => Printed::atom(concat(&[&utf16("set "), &name, &head, &semicolon])),
        }
    }

    fn print_mapped_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        // `GenerateNamesForShadowedTypeParams` wraps some mapped types in a conditional type.
        if builder.flags & 4 != 0 {
            self.unported("printing mapped types with names for shadowed type parameters");
        }
        let declaration = self.object(t).declaration;
        let readonly = self.child(declaration, F::ReadonlyToken);
        let question = self.child(declaration, F::QuestionToken);
        let template = self.get_template_type_from_mapped_type(t);
        let parameter = self.get_type_parameter_from_mapped_type(t);
        let constraint = if self.is_mapped_type_with_keyof_constraint_declaration(t) {
            let modifiers_type = self.get_modifiers_type_from_mapped_type(t);
            let operand = self.print_type(modifiers_type, builder).operator_operand();
            concat(&[&utf16("keyof "), &operand])
        } else {
            let constraint = self.get_constraint_type_from_mapped_type(t);
            self.print_type(constraint, builder).text
        };
        let symbol = self.ty(parameter).symbol;
        let name = self.symbol_name_as_written(symbol);
        let name_type = self.get_name_type_from_mapped_type(t);
        let name_type = name_type.map(|n| self.print_type(n, builder).text);
        let optional = self.get_mapped_type_modifiers(t) & super::mapped::modifiers::INCLUDE_OPTIONAL != 0;
        let template = self.remove_missing_type(template, optional);
        let template = self.print_type(template, builder).text;
        builder.length += 10;
        let mut text = utf16("{ ");
        if readonly.is_some() {
            text.extend(utf16(match self.kind(readonly) {
                k::PLUS_TOKEN => "+readonly ",
                k::MINUS_TOKEN => "-readonly ",
                _ => "readonly ",
            }));
        }
        text.extend(utf16("["));
        text.extend(name);
        text.extend(utf16(" in "));
        text.extend(constraint);
        if let Some(name_type) = name_type {
            text.extend(utf16(" as "));
            text.extend(name_type);
        }
        text.extend(utf16("]"));
        if question.is_some() {
            text.extend(utf16(match self.kind(question) {
                k::PLUS_TOKEN => "+?",
                k::MINUS_TOKEN => "-?",
                _ => "?",
            }));
        }
        text.extend(utf16(": "));
        text.extend(template);
        text.extend(utf16("; }"));
        Printed::atom(text)
    }

    fn print_substitution_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let TypeData::Substitution { base_type, .. } = self.ty(t).data else {
            return Printed::word("?");
        };
        let base = self.print_type(base_type, builder);
        if !self.is_no_infer_type(t) {
            return base;
        }
        let symbol = self.get_global_symbol("NoInfer", sf::TYPE, false);
        if symbol == 0 {
            return base;
        }
        self.print_symbol(symbol, builder, sf::TYPE, Some(vec![base]))
    }

    fn print_infer_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let symbol = self.ty(t).symbol;
        let mut text = utf16("infer ");
        let name = self.symbol_name_as_written(symbol);
        builder.length += name.len() + 6;
        text.extend(name);
        if let Some(constraint) = self.get_constraint_of_type_parameter(t) {
            let inferred = self.get_inferred_type_parameter_constraint(t);
            if !(inferred != 0 && self.is_type_identical_to(constraint, inferred)) {
                builder.length += 9;
                text.extend(utf16(" extends "));
                text.extend(self.print_type(constraint, builder).text);
            }
        }
        Printed::of(Shape::Infer, text)
    }

    fn print_conditional_type(&mut self, t: TypeId, builder: &mut Builder) -> Printed {
        let (check, extends) = self.conditional_check_and_extends(t);
        let check = self.print_type(check, builder);
        let needed = matches!(check.shape, Shape::Function | Shape::Conditional);
        let check = check.wrapped(needed);
        builder.length += 15;
        let parameters = self.conditional_root(t).infer_type_parameters.as_ref().map(|p| p.to_vec()).unwrap_or_default();
        let saved = std::mem::replace(&mut builder.infer_parameters, parameters);
        let extends = self.print_type(extends, builder);
        builder.infer_parameters = saved;
        let needed = extends.shape == Shape::Conditional;
        let extends = extends.wrapped(needed);
        let true_type = self.get_true_type_from_conditional_type(t);
        let true_type = self.print_branch(true_type, builder);
        let false_type = self.get_false_type_from_conditional_type(t);
        let false_type = self.print_branch(false_type, builder);
        Printed::of(
            Shape::Conditional,
            concat(&[&check, &utf16(" extends "), &extends, &utf16(" ? "), &true_type, &utf16(" : "), &false_type]),
        )
    }

    /// `typeToTypeNodeOrCircularityElision`.
    fn print_branch(&mut self, t: TypeId, builder: &mut Builder) -> Vec<u16> {
        if self.flags(t) & tf::UNION != 0 {
            if builder.visited.contains(&t) {
                return self.elided(builder).text;
            }
            return self.visit_and_transform(t, builder, |c, t, b| c.print_type(t, b)).text;
        }
        self.print_type(t, builder).text
    }

    fn print_type_parameter(&mut self, t: TypeId, builder: &mut Builder) -> Vec<u16> {
        let constraint = self.get_constraint_of_type_parameter(t);
        let constraint = constraint.map(|c| {
            // As written, when the written node still says the same.
            let written = match self.get_constraint_declaration(t) {
                Some(node) if self.get_type_from_type_node(node) == c => self.try_reuse_type_node(node, builder),
                _ => None,
            };
            written.unwrap_or_else(|| self.print_type(c, builder)).text
        });
        let modifiers = self.get_type_parameter_modifiers(t);
        let mut text = Vec::new();
        for (bit, word) in [(mf::CONST, "const "), (mf::IN, "in "), (mf::OUT, "out ")] {
            if modifiers & bit != 0 {
                text.extend(utf16(word));
            }
        }
        let symbol = self.ty(t).symbol;
        let name = self.symbol_name_as_written(symbol);
        text.extend(name);
        if let Some(constraint) = constraint {
            text.extend(utf16(" extends "));
            text.extend(constraint);
        }
        let default = self.get_default_from_type_parameter(t);
        if default != 0 {
            text.extend(utf16(" = "));
            text.extend(self.print_type(default, builder).text);
        }
        text
    }

    /// The parameters of a signature, with a rest parameter of a tuple type spread out.
    fn expanded_parameters(&mut self, signature: SignatureId) -> Vec<Parameter> {
        let symbols: Vec<SymbolId> = self.signatures[signature as usize].parameters.to_vec();
        let mut parameters: Vec<Parameter> = symbols.iter().map(|&s| Parameter::Symbol(s)).collect();
        if self.signatures[signature as usize].flags & 1 == 0 {
            return parameters;
        }
        let rest = *symbols.last().expect("a rest parameter");
        let rest_type = self.get_type_of_symbol(rest);
        if !self.is_tuple_type(rest_type) {
            if self.flags(rest_type) & tf::UNION != 0 && self.types_of(rest_type).iter().all(|&t| self.is_tuple_type(t)) {
                // The first of the expansions.
                let first = self.types_of(rest_type)[0];
                return self.expand_rest(signature, parameters, first, rest);
            }
            return parameters;
        }
        parameters = self.expand_rest(signature, parameters, rest_type, rest);
        parameters
    }

    fn expand_rest(&mut self, signature: SignatureId, mut parameters: Vec<Parameter>, tuple: TypeId, rest: SymbolId) -> Vec<Parameter> {
        let _ = rest;
        parameters.pop();
        let rest_index = parameters.len();
        let elements = self.get_type_arguments(tuple).to_vec();
        let element_flags = self.tuple_element_flags(tuple);
        let mut names: Vec<Vec<u16>> = Vec::new();
        for i in 0..elements.len() {
            let atom = self.get_parameter_name_at_position(signature, rest_index + i);
            let mut name = self.atoms.get(atom).to_vec();
            let mut counter = 1;
            while names.contains(&name) {
                name = concat(&[self.atoms.get(atom), &utf16(&format!("_{counter}"))]);
                counter += 1;
            }
            names.push(name);
        }
        for (i, element) in elements.into_iter().enumerate() {
            let flags_ = element_flags.get(i).copied().unwrap_or(ef::REQUIRED);
            let t = if flags_ & ef::REST != 0 { self.create_array_type(element, false) } else { element };
            parameters.push(Parameter::Element {
                name: names[i].clone(),
                t,
                rest: flags_ & ef::VARIABLE != 0,
                optional: flags_ & ef::OPTIONAL != 0,
            });
        }
        parameters
    }

    fn print_parameter(&mut self, parameter: Parameter, builder: &mut Builder) -> Vec<u16> {
        let symbol = match parameter {
            Parameter::Element { name, t, rest, optional } => {
                builder.length += name.len() + 3;
                let type_text = self.print_type(t, builder).text;
                let dots = if rest { "..." } else { "" };
                let question = if optional { "?" } else { "" };
                return concat(&[&utf16(dots), &name, &utf16(question), &utf16(": "), &type_text]);
            }
            Parameter::Symbol(symbol) => symbol,
        };
        let declaration = self
            .symbol(symbol)
            .declarations
            .iter()
            .copied()
            .find(|&d| self.kind(d) == k::PARAMETER);
        let mut t = self.get_type_of_symbol(symbol);
        if let Some(declaration) = declaration {
            if self.requires_adding_implicit_undefined(declaration) {
                t = self.get_optional_type(t, false);
            }
        }
        let type_text = self.print_type(t, builder).text;
        let check = self.get_check_flags(symbol);
        let rest = declaration.is_some_and(|d| self.child(d, F::DotDotDotToken).is_some()) || check & cf::REST_PARAMETER != 0;
        let optional = declaration.is_some_and(|d| self.is_optional_parameter(d)) || check & cf::OPTIONAL_PARAMETER != 0;
        let name = match declaration {
            Some(declaration) => {
                let name = self.name(declaration);
                if name.is_none() {
                    self.symbol_name(symbol)
                } else {
                    self.print_binding_name(name)
                }
            }
            None => self.symbol_name(symbol),
        };
        builder.length += self.symbol_name(symbol).len() + 3;
        let dots = if rest { "..." } else { "" };
        let question = if optional { "?" } else { "" };
        concat(&[&utf16(dots), &name, &utf16(question), &utf16(": "), &type_text])
    }

    /// A parameter's name or binding pattern, without its initializers.
    fn print_binding_name(&mut self, name: Node) -> Vec<u16> {
        match self.kind(name) {
            k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN => {
                let object = self.kind(name) == k::OBJECT_BINDING_PATTERN;
                let mut elements = Vec::new();
                for element in self.elements(name, F::Elements) {
                    if self.kind(element) == k::OMITTED_EXPRESSION {
                        elements.push(Vec::new());
                        continue;
                    }
                    let mut text = Vec::new();
                    if self.child(element, F::DotDotDotToken).is_some() {
                        text.extend(utf16("..."));
                    }
                    let property = self.child(element, F::PropertyName);
                    if property.is_some() {
                        text.extend(self.text_of_node(property));
                        text.extend(utf16(": "));
                    }
                    let inner = self.name(element);
                    text.extend(self.print_binding_name(inner));
                    elements.push(text);
                }
                if elements.is_empty() {
                    return utf16(if object { "{}" } else { "[]" });
                }
                let trailing = self.list_info(name, F::Elements).is_some_and(|(_, _, comma)| comma);
                let mut inner = join(elements, ", ");
                if trailing || self.elements(name, F::Elements).last().is_some_and(|&e| self.kind(e) == k::OMITTED_EXPRESSION) {
                    inner.push(u16::from(b','));
                }
                if object {
                    concat(&[&utf16("{ "), &inner, &utf16(" }")])
                } else {
                    concat(&[&utf16("["), &inner, &utf16("]")])
                }
            }
            k::QUALIFIED_NAME => {
                let right = self.child(name, F::Right);
                self.text_u16(right).to_vec()
            }
            _ => self.text_of_node(name),
        }
    }

    pub(crate) fn requires_adding_implicit_undefined(&mut self, parameter: Node) -> bool {
        if !self.strict_null_checks() {
            return false;
        }
        let initializer = self.initializer(parameter).is_some();
        let property = self.has_modifier(parameter, mf::PARAMETER_PROPERTY_MODIFIER);
        let optional = self.is_optional_parameter(parameter);
        let required_initialized = !optional && initializer && !property;
        let optional_property = optional && !initializer && property;
        if !(required_initialized || optional_property) {
            return false;
        }
        let type_node = self.get_effective_type_annotation_node(parameter);
        if type_node.is_none() {
            return true;
        }
        let t = self.get_type_from_type_node(type_node);
        !(self.is_error_type(t) || self.contains_undefined_type(t))
    }

    pub(crate) fn is_optional_parameter(&mut self, node: Node) -> bool {
        if self.is_in_js_file(node) {
            self.unported("optional parameters in JavaScript");
        }
        if self.child(node, F::QuestionToken).is_some() {
            return true;
        }
        if self.kind(node) != k::PARAMETER {
            return false;
        }
        let function = self.parent(node);
        if self.initializer(node).is_some() {
            let signature = self.get_signature_from_declaration(function);
            let index = self.elements(function, F::Parameters).iter().position(|&p| p == node).unwrap_or(0);
            return index >= self.get_min_argument_count(signature, 3);
        }
        // A parameter of an immediately called function past its arguments.
        let mut current = function;
        let mut parent = self.parent(current);
        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            current = parent;
            parent = self.parent(current);
        }
        if matches!(self.kind(function), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
            && self.kind(parent) == k::CALL_EXPRESSION
            && self.expression(parent) == current
        {
            let arguments = self.elements(parent, F::Arguments).len();
            let index = self.elements(function, F::Parameters).iter().position(|&p| p == node).unwrap_or(0);
            return self.type_node(node).is_none() && self.child(node, F::DotDotDotToken).is_none() && index >= arguments;
        }
        false
    }

    // Names.

    /// `getNameOfSymbolAsWritten`.
    pub(crate) fn symbol_name_as_written(&mut self, symbol: SymbolId) -> Vec<u16> {
        let declarations = self.symbol(symbol).declarations.clone();
        if let Some(&first) = declarations.first() {
            let named = declarations.iter().copied().find(|&d| self.name_of_declaration(d).is_some());
            if let Some(declaration) = named {
                let name = self.name_of_declaration(declaration);
                if self.kind(name) == k::COMPUTED_PROPERTY_NAME && self.get_check_flags(symbol) & cf::LATE == 0 {
                    if let Some(name_type) = self.links(symbol).name_type {
                        if self.flags(name_type) & (tf::STRING_LITERAL | tf::NUMBER_LITERAL) != 0 {
                            return self.print_property_name(symbol);
                        }
                    }
                }
                return self.declaration_name_to_string(name);
            }
            let parent = self.parent(first);
            if parent.is_some() && self.kind(parent) == k::VARIABLE_DECLARATION {
                let name = self.name(parent);
                return self.declaration_name_to_string(name);
            }
            match self.kind(first) {
                k::CLASS_EXPRESSION => return utf16("(Anonymous class)"),
                k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => return utf16("(Anonymous function)"),
                _ => {}
            }
        }
        self.symbol_name(symbol)
    }

    /// The symbol behind the module's name, written as an import type writes it.
    fn module_specifier_of(&mut self, symbol: SymbolId) -> Option<Vec<u16>> {
        if self.symbol(symbol).flags & sf::MODULE == 0 {
            return None;
        }
        let name = self.atoms.get(self.symbol(symbol).name).to_vec();
        let file = self.get_declaration_of_kind(symbol, k::SOURCE_FILE);
        let quoted_name = name.len() > 1 && name.first() == Some(&34) && name.last() == Some(&34);
        if file.is_some() && !self.is_external_or_common_js_module(file.file) {
            return None;
        }
        // Without a file to write it from, TypeScript takes the quoted name of the module.
        if quoted_name {
            return Some(name[1..name.len() - 1].to_vec());
        }
        file.is_some().then(|| utf16(&self.program.files[file.file as usize].file_name))
    }

    /// The name of a symbol with the namespaces and modules around it.
    fn qualified_name(&mut self, symbol: SymbolId) -> Vec<u16> {
        let parent = self.get_parent_of_symbol(symbol);
        let name = self.symbol_name_as_written(symbol);
        if parent == 0 || parent == symbol || self.symbol(parent).flags & (sf::TYPE_LITERAL | sf::OBJECT_LITERAL) != 0 {
            return name;
        }
        if let Some(specifier) = self.module_specifier_of(parent) {
            return concat(&[&utf16("import("), &quoted(&specifier, 34), &utf16(")."), &name]);
        }
        if self.symbol(parent).flags & (sf::MODULE | sf::ENUM) == 0 {
            return name;
        }
        let outer = self.qualified_name(parent);
        concat(&[&outer, &utf16("."), &name])
    }

    fn is_global_value(&mut self, symbol: SymbolId) -> bool {
        if symbol == 0 || self.symbol(symbol).parent != 0 {
            return false;
        }
        let name = self.symbol(symbol).name;
        let globals = self.globals;
        let found = self.table_get(globals, name);
        found != 0 && self.get_merged_symbol(found) == symbol
    }

    fn entity_name_with_arguments(&mut self, symbol: SymbolId, arguments: Vec<Printed>) -> Vec<u16> {
        let mut name = self.qualified_name(symbol);
        if !arguments.is_empty() {
            name.push(u16::from(b'<'));
            name.extend(join(arguments.into_iter().map(|a| a.text).collect(), ", "));
            name.push(u16::from(b'>'));
        }
        name
    }

    fn print_symbol(&mut self, symbol: SymbolId, builder: &mut Builder, meaning: u32, arguments: Option<Vec<Printed>>) -> Printed {
        let query = meaning == sf::VALUE;
        if let Some(specifier) = self.module_specifier_of(symbol) {
            builder.length += specifier.len() + 10;
            let import = concat(&[&utf16("import("), &quoted(&specifier, 34), &utf16(")")]);
            return if query {
                Printed::of(Shape::Query, concat(&[&utf16("typeof "), &import]))
            } else {
                Printed::atom(import)
            };
        }
        let mut name = if builder.flags & flags::USE_FULLY_QUALIFIED_TYPE != 0 && self.symbol(symbol).flags & sf::TYPE_PARAMETER == 0 {
            self.qualified_name(symbol)
        } else {
            self.symbol_name_as_written(symbol)
        };
        // TypeScript counts the first name of the chain twice.
        let first = name.iter().position(|&c| c == u16::from(b'.')).unwrap_or(name.len());
        builder.length += name.len() + 1 + first + 1;
        let mut named = None;
        match arguments {
            Some(arguments) if !arguments.is_empty() => {
                name.push(u16::from(b'<'));
                name.extend(join(arguments.into_iter().map(|a| a.text).collect(), ", "));
                name.push(u16::from(b'>'));
            }
            _ => named = Some((symbol, 0)),
        }
        if query {
            Printed::of(Shape::Query, concat(&[&utf16("typeof "), &name]))
        } else {
            Printed { shape: Shape::Atom, text: name, named }
        }
    }
}

enum SignatureShape {
    FunctionType,
    ConstructorType,
    Call,
    Construct,
    Method(Vec<u16>),
    Get(Vec<u16>),
    Set(Vec<u16>),
}

enum Parameter {
    Symbol(SymbolId),
    Element { name: Vec<u16>, t: TypeId, rest: bool, optional: bool },
}
