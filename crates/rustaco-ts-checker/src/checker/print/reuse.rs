//! The node builder's reuse of written type nodes (`tryReuseExistingTypeNode`), printed as
//! TypeScript's printer prints them.

use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::{concat, join, Builder, Printed, Shape, Checker};
use crate::checker::data::*;
use crate::checker::declared::utf16;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf, type_flags as tf};

impl<'p> Checker<'p> {
    /// The type a written node stands for, under the mapper of the signature being printed.
    fn reused_node_type(&mut self, node: Node, builder: &Builder) -> (TypeId, bool) {
        let t = self.get_type_from_type_node(node);
        if builder.mapper == 0 {
            return (t, false);
        }
        let mapped = self.instantiate_type(t, builder.mapper);
        (mapped, mapped != t)
    }

    /// `canReuseTypeNode`
    fn can_reuse_type_node(&mut self, node: Node, builder: &Builder) -> bool {
        if self.reused_node_type(node, builder).1 {
            return false;
        }
        match self.kind(node) {
            k::TYPE_REFERENCE => {
                if self.is_const_type_reference(node) {
                    return false;
                }
                let name = self.child(node, F::TypeName);
                let mut symbol = self.resolve_entity_name(name, sf::TYPE, true, true, Node::NONE);
                if symbol == 0 {
                    symbol = self.resolve_entity_name(name, sf::NAMESPACE, true, true, Node::NONE);
                }
                if symbol == 0 {
                    return false;
                }
                if self.symbol(symbol).flags & sf::TYPE_PARAMETER != 0 && builder.mapper != 0 {
                    let declared = self.get_declared_type_of_symbol(symbol);
                    if self.instantiate_type(declared, builder.mapper) != declared {
                        return false;
                    }
                }
                true
            }
            k::TYPE_OPERATOR if self.operator(node) == k::UNIQUE_KEYWORD => {
                builder.enclosing.is_some() && self.ancestors_include(node, builder.enclosing)
            }
            _ => true,
        }
    }

    fn ancestors_include(&self, mut node: Node, ancestor: Node) -> bool {
        while node.is_some() {
            if node == ancestor {
                return true;
            }
            node = self.parent(node);
        }
        false
    }

    /// `tryReuseExistingTypeNode`: the written node, or nothing when it cannot stand here.
    pub(super) fn try_reuse_type_node(&mut self, node: Node, builder: &mut Builder) -> Option<Printed> {
        if !self.can_reuse_type_node(node, builder) {
            return None;
        }
        let length = builder.length;
        let mut failed = false;
        let printed = self.reuse_type(node, builder, &mut failed);
        if failed {
            builder.length = length;
            return None;
        }
        builder.length += (self.end(node) - self.pos(node)) as usize;
        Some(printed)
    }

    /// Whether the name a written node starts with means the same where the type is printed.
    fn entity_name_is_reusable(&mut self, name: Node, meaning: u32, builder: &Builder) -> bool {
        if builder.enclosing.is_none() {
            return true;
        }
        let mut leftmost = name;
        loop {
            match self.kind(leftmost) {
                k::QUALIFIED_NAME => leftmost = self.child(leftmost, F::Left),
                k::PROPERTY_ACCESS_EXPRESSION => leftmost = self.expression(leftmost),
                _ => break,
            }
        }
        if self.kind(leftmost) != k::IDENTIFIER {
            return true;
        }
        let meaning = if leftmost != name { sf::NAMESPACE } else { meaning };
        let written = self.resolve_entity_name(leftmost, meaning, true, true, Node::NONE);
        let here = self.resolve_entity_name(leftmost, meaning, true, true, builder.enclosing);
        if written != 0 && self.symbol(written).flags & sf::TYPE_PARAMETER != 0 {
            return true;
        }
        if here == self.unknown_symbol || (here == 0) != (written == 0) {
            return false;
        }
        written == 0 || {
            let a = self.get_export_symbol_of_value_symbol_if_exported(here);
            let b = self.get_export_symbol_of_value_symbol_if_exported(written);
            self.get_merged_symbol(a) == self.get_merged_symbol(b)
        }
    }

    /// One type node, falling back to the type it stands for when a name in it cannot be kept.
    fn reuse_type(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Printed {
        match self.reuse_type_worker(node, builder, failed) {
            Some(printed) => printed,
            None => {
                let (t, _) = self.reused_node_type(node, builder);
                self.print_type(t, builder)
            }
        }
    }

    fn reuse_types(&mut self, nodes: Vec<Node>, builder: &mut Builder, failed: &mut bool) -> Vec<Printed> {
        nodes.into_iter().map(|n| self.reuse_type(n, builder, failed)).collect()
    }

    fn reuse_type_arguments(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let arguments = self.elements(node, F::TypeArguments);
        if arguments.is_empty() {
            return Vec::new();
        }
        let printed = self.reuse_types(arguments, builder, failed);
        concat(&[&utf16("<"), &join(printed.into_iter().map(|p| p.text).collect(), ", "), &utf16(">")])
    }

    fn reuse_child(&mut self, node: Node, field: F, builder: &mut Builder, failed: &mut bool) -> Printed {
        let child = self.child(node, field);
        if child.is_none() {
            return Printed::word("any");
        }
        self.reuse_type(child, builder, failed)
    }

    fn reuse_type_worker(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Option<Printed> {
        let kind = self.kind(node);
        Some(match kind {
            k::TYPE_REFERENCE => {
                if !self.can_reuse_type_node(node, builder) {
                    return None;
                }
                let name = self.child(node, F::TypeName);
                if !self.entity_name_is_reusable(name, sf::TYPE, builder) {
                    return None;
                }
                let text = self.reuse_entity_name(name);
                let arguments = self.reuse_type_arguments(node, builder, failed);
                Printed::atom(concat(&[&text, &arguments]))
            }
            k::TYPE_QUERY => {
                let name = self.child(node, F::ExprName);
                if !self.entity_name_is_reusable(name, sf::VALUE | sf::EXPORT_VALUE, builder) {
                    return None;
                }
                let text = self.reuse_entity_name(name);
                let arguments = self.reuse_type_arguments(node, builder, failed);
                Printed::of(Shape::Query, concat(&[&utf16("typeof "), &text, &arguments]))
            }
            k::INDEXED_ACCESS_TYPE => {
                let object = self.reuse_child(node, F::ObjectType, builder, failed).postfix_operand();
                let index = self.reuse_child(node, F::IndexType, builder, failed).text;
                Printed::atom(concat(&[&object, &utf16("["), &index, &utf16("]")]))
            }
            k::TYPE_OPERATOR => {
                let word = match self.operator(node) {
                    k::KEY_OF_KEYWORD => "keyof ",
                    k::UNIQUE_KEYWORD => "unique ",
                    _ => "readonly ",
                };
                let operand = self.reuse_child(node, F::Type, builder, failed).operator_operand();
                Printed::of(Shape::Operator, concat(&[&utf16(word), &operand]))
            }
            k::PARENTHESIZED_TYPE => {
                let inner = self.reuse_child(node, F::Type, builder, failed).text;
                Printed::atom(concat(&[&utf16("("), &inner, &utf16(")")]))
            }
            k::ARRAY_TYPE => {
                let element = self.reuse_child(node, F::ElementType, builder, failed).postfix_operand();
                Printed::atom(concat(&[&element, &utf16("[]")]))
            }
            k::OPTIONAL_TYPE => {
                let element = self.reuse_child(node, F::Type, builder, failed).postfix_operand();
                Printed::atom(concat(&[&element, &utf16("?")]))
            }
            k::REST_TYPE => {
                let element = self.reuse_child(node, F::Type, builder, failed).text;
                Printed::atom(concat(&[&utf16("..."), &element]))
            }
            k::NAMED_TUPLE_MEMBER => {
                let dots = if self.child(node, F::DotDotDotToken).is_some() { "..." } else { "" };
                let question = if self.child(node, F::QuestionToken).is_some() { "?" } else { "" };
                let name = self.name(node);
                let name = self.text_of_node(name);
                let inner = self.reuse_child(node, F::Type, builder, failed).text;
                Printed::atom(concat(&[&utf16(dots), &name, &utf16(question), &utf16(": "), &inner]))
            }
            k::TUPLE_TYPE => {
                let elements = self.elements(node, F::Elements);
                let printed = self.reuse_types(elements, builder, failed);
                let inner = join(printed.into_iter().map(|p| p.text).collect(), ", ");
                Printed::atom(concat(&[&utf16("["), &inner, &utf16("]")]))
            }
            k::UNION_TYPE | k::INTERSECTION_TYPE => {
                let union = kind == k::UNION_TYPE;
                let types = self.elements(node, F::Types);
                let printed = self.reuse_types(types, builder, failed);
                let members: Vec<Vec<u16>> =
                    printed.into_iter().map(|p| if union { p.union_member() } else { p.intersection_member() }).collect();
                let shape = if union { Shape::Union } else { Shape::Intersection };
                Printed::of(shape, join(members, if union { " | " } else { " & " }))
            }
            k::CONDITIONAL_TYPE => {
                let check = self.reuse_child(node, F::CheckType, builder, failed);
                let check = if check.shape == Shape::Conditional || check.shape == Shape::Function {
                    check.wrapped(true)
                } else {
                    check.text
                };
                let extends = self.reuse_child(node, F::ExtendsType, builder, failed).text;
                let when_true = self.reuse_child(node, F::TrueType, builder, failed).text;
                let when_false = self.reuse_child(node, F::FalseType, builder, failed).text;
                let text = concat(&[
                    &check,
                    &utf16(" extends "),
                    &extends,
                    &utf16(" ? "),
                    &when_true,
                    &utf16(" : "),
                    &when_false,
                ]);
                Printed::of(Shape::Conditional, text)
            }
            k::INFER_TYPE => {
                let parameter = self.child(node, F::TypeParameter);
                let printed = self.reuse_type_parameter(parameter, builder, failed);
                Printed::of(Shape::Infer, concat(&[&utf16("infer "), &printed]))
            }
            k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE => {
                let head = self.reuse_signature_head(node, builder, failed);
                let returned = self.reuse_child(node, F::Type, builder, failed).text;
                let mut text = Vec::new();
                if kind == k::CONSTRUCTOR_TYPE {
                    if u::has_syntactic_modifier(self.tree(node), node.id, mf::ABSTRACT) {
                        text.extend(utf16("abstract "));
                    }
                    text.extend(utf16("new "));
                }
                text.extend(head);
                text.extend(utf16(" => "));
                text.extend(returned);
                Printed::of(Shape::Function, text)
            }
            k::TYPE_LITERAL => {
                let members = self.members_of(node);
                let printed: Vec<Vec<u16>> =
                    members.into_iter().map(|m| self.reuse_type_member(m, builder, failed)).collect();
                if printed.is_empty() {
                    Printed::word("{}")
                } else {
                    Printed::atom(concat(&[&utf16("{ "), &join(printed, " "), &utf16(" }")]))
                }
            }
            k::LITERAL_TYPE => {
                let literal = self.child(node, F::Literal);
                if self.kind(literal) == k::PREFIX_UNARY_EXPRESSION {
                    let operand = self.child(literal, F::Operand);
                    Printed::atom(concat(&[&utf16("-"), &self.text_of_node(operand)]))
                } else {
                    Printed::atom(self.text_of_node(literal))
                }
            }
            k::TYPE_PREDICATE => {
                let asserts = if self.child(node, F::AssertsModifier).is_some() { "asserts " } else { "" };
                let parameter = self.child(node, F::ParameterName);
                if self.kind(parameter) == k::IDENTIFIER && !self.entity_name_is_reusable(parameter, sf::VALUE, builder) {
                    *failed = true;
                }
                let mut text = concat(&[&utf16(asserts), &self.text_of_node(parameter)]);
                let type_node = self.type_node(node);
                if type_node.is_some() {
                    text.extend(utf16(" is "));
                    let inner = self.reuse_type(type_node, builder, failed).text;
                    text.extend(inner);
                }
                Printed::atom(text)
            }
            k::TEMPLATE_LITERAL_TYPE => {
                let head = self.child(node, F::Head);
                let mut text = self.text_of_node(head);
                for span in self.elements(node, F::TemplateSpans) {
                    let inner = self.reuse_child(span, F::Type, builder, failed).text;
                    text.extend(inner);
                    let literal = self.child(span, F::Literal);
                    text.extend(self.text_of_node(literal));
                }
                Printed::atom(text)
            }
            k::MAPPED_TYPE => return None,
            k::IMPORT_TYPE => return None,
            _ => {
                let (t, _) = self.reused_node_type(node, builder);
                // Keywords and `this`.
                if self.ty(t).flags & tf::OBJECT == 0 || kind == k::THIS_TYPE {
                    Printed::atom(self.text_of_node(node))
                } else {
                    return None;
                }
            }
        })
    }

    fn reuse_entity_name(&mut self, name: Node) -> Vec<u16> {
        match self.kind(name) {
            k::QUALIFIED_NAME => {
                let left = self.child(name, F::Left);
                let right = self.child(name, F::Right);
                concat(&[&self.reuse_entity_name(left), &utf16("."), &self.text_of_node(right)])
            }
            k::PROPERTY_ACCESS_EXPRESSION => {
                let left = self.expression(name);
                let right = self.name(name);
                concat(&[&self.reuse_entity_name(left), &utf16("."), &self.text_of_node(right)])
            }
            _ => self.text_of_node(name),
        }
    }

    fn reuse_type_parameter(&mut self, parameter: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let mut text = Vec::new();
        for modifier in self.elements(parameter, F::Modifiers) {
            text.extend(self.text_of_node(modifier));
            text.push(u16::from(b' '));
        }
        let name = self.name(parameter);
        text.extend(self.text_of_node(name));
        for (field, word) in [(F::Constraint, " extends "), (F::Default, " = ")] {
            let child = self.child(parameter, field);
            if child.is_some() {
                text.extend(utf16(word));
                let inner = self.reuse_type(child, builder, failed).text;
                text.extend(inner);
            }
        }
        text
    }

    /// `<T>(a: A)` of a written signature.
    fn reuse_signature_head(&mut self, node: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let type_parameters = self.elements(node, F::TypeParameters);
        let mut text = Vec::new();
        if !type_parameters.is_empty() {
            let printed: Vec<Vec<u16>> =
                type_parameters.into_iter().map(|p| self.reuse_type_parameter(p, builder, failed)).collect();
            text = concat(&[&utf16("<"), &join(printed, ", "), &utf16(">")]);
        }
        let parameters = self.parameters_of(node);
        let printed: Vec<Vec<u16>> = parameters.into_iter().map(|p| self.reuse_parameter(p, builder, failed)).collect();
        text.extend(concat(&[&utf16("("), &join(printed, ", "), &utf16(")")]));
        text
    }

    fn reuse_parameter(&mut self, parameter: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let dots = if self.child(parameter, F::DotDotDotToken).is_some() { "..." } else { "" };
        let question = if self.child(parameter, F::QuestionToken).is_some() { "?" } else { "" };
        let name = self.name(parameter);
        let name = self.print_binding_name(name);
        let type_node = self.type_node(parameter);
        let t = if type_node.is_some() { self.reuse_type(type_node, builder, failed).text } else { utf16("any") };
        concat(&[&utf16(dots), &name, &utf16(question), &utf16(": "), &t])
    }

    /// The name of a member of a written type literal.
    fn reuse_member_name(&mut self, name: Node, builder: &Builder, failed: &mut bool) -> Vec<u16> {
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            let expression = self.expression(name);
            if matches!(self.kind(expression), k::IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION) {
                if !self.entity_name_is_reusable(expression, sf::VALUE | sf::EXPORT_VALUE, builder) {
                    *failed = true;
                }
                return concat(&[&utf16("["), &self.reuse_entity_name(expression), &utf16("]")]);
            }
        }
        self.text_of_node(name)
    }

    fn reuse_type_member(&mut self, member: Node, builder: &mut Builder, failed: &mut bool) -> Vec<u16> {
        let kind = self.kind(member);
        let mut text = Vec::new();
        if u::has_syntactic_modifier(self.tree(member), member.id, mf::READONLY) {
            text.extend(utf16("readonly "));
        }
        let name = self.name(member);
        let name = if name.is_some() { self.reuse_member_name(name, builder, failed) } else { Vec::new() };
        let question = if self.child(member, F::QuestionToken).is_some() { "?" } else { "" };
        let type_node = self.type_node(member);
        let annotation = |checker: &mut Self, builder: &mut Builder, failed: &mut bool| {
            if type_node.is_some() {
                checker.reuse_type(type_node, builder, failed).text
            } else {
                utf16("any")
            }
        };
        match kind {
            k::PROPERTY_SIGNATURE => {
                let t = annotation(self, builder, failed);
                text.extend(concat(&[&name, &utf16(question), &utf16(": "), &t]));
            }
            k::INDEX_SIGNATURE => {
                let parameters = self.parameters_of(member);
                let printed: Vec<Vec<u16>> =
                    parameters.into_iter().map(|p| self.reuse_parameter(p, builder, failed)).collect();
                let t = annotation(self, builder, failed);
                text.extend(concat(&[&utf16("["), &join(printed, ", "), &utf16("]: "), &t]));
            }
            k::GET_ACCESSOR => {
                let head = self.reuse_signature_head(member, builder, failed);
                let t = annotation(self, builder, failed);
                text.extend(concat(&[&utf16("get "), &name, &head, &utf16(": "), &t]));
            }
            k::SET_ACCESSOR => {
                let head = self.reuse_signature_head(member, builder, failed);
                text.extend(concat(&[&utf16("set "), &name, &head]));
            }
            _ => {
                if kind == k::CONSTRUCT_SIGNATURE {
                    text.extend(utf16("new "));
                }
                let head = self.reuse_signature_head(member, builder, failed);
                let t = annotation(self, builder, failed);
                text.extend(concat(&[&name, &utf16(question), &head, &utf16(": "), &t]));
            }
        }
        text.push(u16::from(b';'));
        text
    }
}
