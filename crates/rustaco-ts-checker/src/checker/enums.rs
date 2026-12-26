//! Enum member values and the constant evaluator (`createEvaluator`).

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::{number_to_string, string_to_number};
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::{node_check_flags as ncf, symbol_flags as sf, type_flags as tf, union_reduction};

#[derive(Clone, Default)]
pub(crate) struct Evaluation {
    pub value: Option<LiteralValue>,
    pub syntactically_string: bool,
    pub other_files: bool,
}

impl Evaluation {
    fn of(value: Option<LiteralValue>) -> Self {
        Evaluation { value, ..Default::default() }
    }
}

/// ECMAScript `ToInt32`.
fn to_int32(value: f64) -> i32 {
    if !value.is_finite() {
        return 0;
    }
    value.trunc().rem_euclid(4294967296.0) as u32 as i32
}

/// ECMAScript `**`, which differs from `powf` for a unit base.
fn exponentiate(base: f64, exponent: f64) -> f64 {
    if exponent.is_nan() || base.abs() == 1.0 && exponent.is_infinite() {
        f64::NAN
    } else {
        base.powf(exponent)
    }
}

impl<'p> Checker<'p> {
    fn number_value(&self, value: &Option<LiteralValue>) -> Option<f64> {
        match value {
            Some(LiteralValue::Number(n)) => Some(*n),
            _ => None,
        }
    }

    fn concatenable(&self, value: &Option<LiteralValue>) -> Option<Vec<u16>> {
        match value {
            Some(LiteralValue::String(a)) => Some(self.atoms.get(*a).to_vec()),
            Some(LiteralValue::Number(n)) => Some(number_to_string(*n)),
            _ => None,
        }
    }

    fn string_evaluation(&mut self, text: &[u16]) -> Evaluation {
        let atom = self.atoms.intern(text);
        Evaluation { value: Some(LiteralValue::String(atom)), syntactically_string: true, other_files: false }
    }

    pub(crate) fn evaluate_string(&mut self, node: Node) -> Option<Vec<u16>> {
        match self.evaluate(node, node).value {
            Some(LiteralValue::String(a)) => Some(self.atoms.get(a).to_vec()),
            _ => None,
        }
    }

    pub(crate) fn evaluate(&mut self, expression: Node, location: Node) -> Evaluation {
        let expression = self.skip_parentheses(expression);
        let kind = self.kind(expression);
        match kind {
            k::PREFIX_UNARY_EXPRESSION => {
                let operand = self.child(expression, F::Operand);
                let mut result = self.evaluate(operand, location);
                result.syntactically_string = false;
                if let Some(n) = self.number_value(&result.value) {
                    let operator = self.operator(expression);
                    let value = match operator {
                        k::PLUS_TOKEN => Some(n),
                        k::MINUS_TOKEN => Some(-n),
                        k::TILDE_TOKEN => Some(f64::from(!to_int32(n))),
                        _ => None,
                    };
                    if let Some(value) = value {
                        result.value = Some(LiteralValue::Number(value));
                        return result;
                    }
                }
                result.value = None;
                result
            }
            k::BINARY_EXPRESSION => {
                let left_node = self.child(expression, F::Left);
                let right_node = self.child(expression, F::Right);
                let token = self.child(expression, F::OperatorToken);
                let operator = self.kind(token);
                let left = self.evaluate(left_node, location);
                let right = self.evaluate(right_node, location);
                let mut result = Evaluation {
                    value: None,
                    syntactically_string: (left.syntactically_string || right.syntactically_string) && operator == k::PLUS_TOKEN,
                    other_files: left.other_files || right.other_files,
                };
                if let (Some(a), Some(b)) = (self.number_value(&left.value), self.number_value(&right.value)) {
                    let shift = (to_int32(b) as u32) & 31;
                    let value = match operator {
                        k::BAR_TOKEN => Some(f64::from(to_int32(a) | to_int32(b))),
                        k::AMPERSAND_TOKEN => Some(f64::from(to_int32(a) & to_int32(b))),
                        k::GREATER_THAN_GREATER_THAN_TOKEN => Some(f64::from(to_int32(a) >> shift)),
                        k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN => Some(f64::from((to_int32(a) as u32) >> shift)),
                        k::LESS_THAN_LESS_THAN_TOKEN => Some(f64::from(to_int32(a) << shift)),
                        k::CARET_TOKEN => Some(f64::from(to_int32(a) ^ to_int32(b))),
                        k::ASTERISK_TOKEN => Some(a * b),
                        k::SLASH_TOKEN => Some(a / b),
                        k::PLUS_TOKEN => Some(a + b),
                        k::MINUS_TOKEN => Some(a - b),
                        k::PERCENT_TOKEN => Some(a % b),
                        k::ASTERISK_ASTERISK_TOKEN => Some(exponentiate(a, b)),
                        _ => None,
                    };
                    result.value = value.map(LiteralValue::Number);
                } else if operator == k::PLUS_TOKEN {
                    if let (Some(mut a), Some(b)) = (self.concatenable(&left.value), self.concatenable(&right.value)) {
                        a.extend(b);
                        result.value = Some(LiteralValue::String(self.atoms.intern(&a)));
                    }
                }
                result
            }
            k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL => {
                let atom = self.text(expression);
                Evaluation { value: Some(LiteralValue::String(atom)), syntactically_string: true, other_files: false }
            }
            k::TEMPLATE_EXPRESSION => {
                let head = self.child(expression, F::Head);
                let mut text = self.text_u16(head).to_vec();
                let mut other_files = false;
                for span in self.elements(expression, F::TemplateSpans) {
                    let inner = self.expression(span);
                    let result = self.evaluate(inner, location);
                    let Some(part) = self.concatenable(&result.value) else {
                        return Evaluation { value: None, syntactically_string: true, other_files: false };
                    };
                    text.extend(part);
                    let literal = self.child(span, F::Literal);
                    text.extend(self.text_u16(literal));
                    other_files |= result.other_files;
                }
                let mut result = self.string_evaluation(&text);
                result.other_files = other_files;
                result
            }
            k::NUMERIC_LITERAL => {
                let text = self.text_u16(expression);
                Evaluation::of(Some(LiteralValue::Number(string_to_number(&text))))
            }
            k::IDENTIFIER => self.evaluate_entity_name(expression, location),
            k::PROPERTY_ACCESS_EXPRESSION if u::is_entity_name_expression(self.tree(expression), expression.id) => {
                self.evaluate_entity_name(expression, location)
            }
            k::ELEMENT_ACCESS_EXPRESSION => self.evaluate_element_access(expression, location),
            _ => Evaluation::default(),
        }
    }

    fn evaluate_entity_name(&mut self, expression: Node, location: Node) -> Evaluation {
        let symbol = self.resolve_entity_name(expression, sf::VALUE, true, false, Node::NONE);
        if symbol == 0 {
            return Evaluation::default();
        }
        if self.kind(expression) == k::IDENTIFIER {
            let text = self.text_u16(expression);
            if text == utf16("Infinity") || text == utf16("-Infinity") || text == utf16("NaN") {
                let name = String::from_utf16_lossy(&text);
                if symbol == self.get_global_symbol(&name, sf::VALUE, false) {
                    return Evaluation::of(Some(LiteralValue::Number(string_to_number(&text))));
                }
            }
        }
        if self.symbol(symbol).flags & sf::ENUM_MEMBER != 0 {
            return self.evaluate_enum_member(expression, symbol, location);
        }
        if self.is_constant_variable(symbol) {
            let declaration = self.symbol(symbol).value_declaration;
            if self.kind(declaration) == k::VARIABLE_DECLARATION
                && self.type_node(declaration).is_none()
                && self.initializer(declaration).is_some()
                && declaration != location
                && self.is_block_scoped_name_declared_before_use(declaration, location)
            {
                let initializer = self.initializer(declaration);
                let mut result = self.evaluate(initializer, declaration);
                if location.file != declaration.file {
                    result.syntactically_string = false;
                    result.other_files = true;
                }
                return result;
            }
        }
        Evaluation::default()
    }

    fn evaluate_element_access(&mut self, expression: Node, location: Node) -> Evaluation {
        let root = self.expression(expression);
        let argument = self.child(expression, F::ArgumentExpression);
        if u::is_entity_name_expression(self.tree(root), root.id)
            && matches!(self.kind(argument), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
        {
            let symbol = self.resolve_entity_name(root, sf::VALUE, true, false, Node::NONE);
            if symbol != 0 && self.symbol(symbol).flags & sf::ENUM != 0 {
                let name = self.text(argument);
                let exports = self.symbol(symbol).exports;
                let member = self.table_get(exports, name);
                if member != 0 {
                    return self.evaluate_enum_member(expression, member, location);
                }
            }
        }
        Evaluation::default()
    }

    fn evaluate_enum_member(&mut self, expression: Node, symbol: SymbolId, location: Node) -> Evaluation {
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() || declaration == location {
            let text = self.symbol_to_string(symbol);
            self.error(expression, d::Property_0_is_used_before_being_assigned, &[&text]);
            return Evaluation::default();
        }
        if !self.is_block_scoped_name_declared_before_use(declaration, location) {
            self.error(
                expression,
                d::A_member_initializer_in_a_enum_declaration_cannot_reference_members_declared_after_it_including_members_defined_in_other_enums,
                &[],
            );
            return Evaluation::of(Some(LiteralValue::Number(0.0)));
        }
        let mut value = self.get_enum_member_value(declaration);
        if self.parent(location) != self.parent(declaration) {
            value.syntactically_string = value.syntactically_string && value.value.is_some();
        }
        value
    }

    pub(crate) fn get_enum_member_value(&mut self, member: Node) -> Evaluation {
        let parent = self.parent(member);
        self.compute_enum_member_values(parent);
        let value = self.node_links(member).enum_member_value.clone();
        let (syntactically_string, other_files) = self.enum_member_origin.get(&member).copied().unwrap_or_default();
        Evaluation { value, syntactically_string, other_files }
    }

    pub(crate) fn compute_enum_member_values(&mut self, node: Node) {
        if self.node_links(node).flags & ncf::ENUM_VALUES_COMPUTED != 0 {
            return;
        }
        self.node_links_mut(node).flags |= ncf::ENUM_VALUES_COMPUTED;
        let mut auto = Some(0.0);
        let mut previous = Node::NONE;
        for member in self.elements(node, F::Members) {
            let result = self.compute_enum_member_value(member, auto, previous);
            auto = self.number_value(&result.value).map(|n| n + 1.0);
            self.node_links_mut(member).enum_member_value = result.value;
            self.enum_member_origin.insert(member, (result.syntactically_string, result.other_files));
            previous = member;
        }
    }

    fn compute_enum_member_value(&mut self, member: Node, auto: Option<f64>, previous: Node) -> Evaluation {
        let name = self.name(member);
        if self.is_computed_non_literal_name(name) {
            self.error(name, d::Computed_property_names_are_not_allowed_in_enums, &[]);
        } else if self.kind(name) == k::BIG_INT_LITERAL {
            self.error(name, d::An_enum_member_cannot_have_a_numeric_name, &[]);
        } else {
            let text = self.get_text_of_property_name(name);
            if super::properties::is_numeric_literal_name(&text)
                && !(text == utf16("Infinity") || text == utf16("-Infinity") || text == utf16("NaN"))
            {
                self.error(name, d::An_enum_member_cannot_have_a_numeric_name, &[]);
            }
        }
        if self.initializer(member).is_some() {
            return self.compute_constant_enum_member_value(member);
        }
        let parent = self.parent(member);
        if self.node_flags(parent) & node_flags::AMBIENT != 0 && !u::is_enum_const(self.tree(parent), parent.id) {
            return Evaluation::default();
        }
        let Some(auto) = auto else {
            self.error(name, d::Enum_member_must_have_initializer, &[]);
            return Evaluation::default();
        };
        if self.program.options.isolated_modules() && previous.is_some() && self.initializer(previous).is_some() {
            let value = self.get_enum_member_value(previous);
            if !(matches!(value.value, Some(LiteralValue::Number(_))) && !value.other_files) {
                self.error(
                    name,
                    d::Enum_member_following_a_non_literal_numeric_member_must_have_an_initializer_when_isolatedModules_is_enabled,
                    &[],
                );
            }
        }
        Evaluation::of(Some(LiteralValue::Number(auto)))
    }

    fn compute_constant_enum_member_value(&mut self, member: Node) -> Evaluation {
        let parent = self.parent(member);
        let is_const = u::is_enum_const(self.tree(parent), parent.id);
        let initializer = self.initializer(member);
        let result = self.evaluate(initializer, member);
        if let Some(value) = result.value.clone() {
            match value {
                LiteralValue::Number(n) if is_const && !n.is_finite() => {
                    let message = if n.is_nan() {
                        d::const_enum_member_initializer_was_evaluated_to_disallowed_value_NaN
                    } else {
                        d::const_enum_member_initializer_was_evaluated_to_a_non_finite_value
                    };
                    self.error(initializer, message, &[]);
                }
                LiteralValue::String(_) if self.program.options.isolated_modules() && !result.syntactically_string => {
                    let parent_name = self.name(parent);
                    let mut text = self.text_u16(parent_name).to_vec();
                    text.push(u16::from(b'.'));
                    let name = self.name(member);
                    text.extend(self.get_text_of_property_name(name));
                    self.error(
                        initializer,
                        d::_0_has_a_string_type_but_must_have_syntactically_recognizable_string_syntax_when_isolatedModules_is_enabled,
                        &[&text],
                    );
                }
                _ => {}
            }
        } else if is_const {
            self.error(initializer, d::const_enum_member_initializers_must_be_constant_expressions, &[]);
        } else if self.node_flags(parent) & node_flags::AMBIENT != 0 {
            self.error(initializer, d::In_ambient_enum_declarations_member_initializer_must_be_constant_expression, &[]);
        } else {
            let t = self.check_expression(initializer, 0);
            let number = self.intrinsics.number;
            self.check_type_assignable_to(
                t,
                number,
                initializer,
                Some(d::Type_0_is_not_assignable_to_type_1_as_required_for_computed_enum_member_values),
            );
        }
        result
    }

    fn is_computed_non_literal_name(&self, name: Node) -> bool {
        if self.kind(name) != k::COMPUTED_PROPERTY_NAME {
            return false;
        }
        let expression = self.expression(name);
        !matches!(self.kind(expression), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL)
    }

    fn get_text_of_property_name(&mut self, name: Node) -> Vec<u16> {
        match self.get_property_name_for_property_name_node(name) {
            Some(atom) => self.atoms.get(atom).to_vec(),
            None => Vec::new(),
        }
    }

    pub(crate) fn compute_declared_type_of_enum(&mut self, symbol: SymbolId) -> TypeId {
        let mut members = Vec::new();
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) != k::ENUM_DECLARATION {
                continue;
            }
            for member in self.elements(declaration, F::Members) {
                if !self.has_bindable_name(member) {
                    continue;
                }
                let member_symbol = self.get_symbol_of_declaration(member);
                let t = match self.get_enum_member_value(member).value {
                    Some(value) => self.get_enum_literal_type(value, symbol, member_symbol),
                    None => self.create_computed_enum_type(member_symbol),
                };
                let fresh = self.get_fresh_type_of_literal_type(t);
                self.links_mut(member_symbol).declared_type = Some(fresh);
                members.push(self.get_regular_type_of_literal_type(fresh));
            }
        }
        if members.is_empty() {
            return self.create_computed_enum_type(symbol);
        }
        let enum_type = self.get_union_type_ex(&members, union_reduction::LITERAL, symbol, None, 0);
        if self.flags(enum_type) & tf::UNION != 0 {
            let ty = self.ty_mut(enum_type);
            ty.flags |= tf::ENUM_LITERAL;
            ty.symbol = symbol;
        }
        enum_type
    }

    fn create_computed_enum_type(&mut self, symbol: SymbolId) -> TypeId {
        let regular = self.create_type(tf::ENUM);
        self.ty_mut(regular).symbol = symbol;
        let fresh = self.create_type(tf::ENUM);
        self.ty_mut(fresh).symbol = symbol;
        self.computed_enum_types.insert(regular, (fresh, regular));
        self.computed_enum_types.insert(fresh, (fresh, regular));
        regular
    }

    fn get_enum_literal_type(&mut self, value: LiteralValue, enumeration: SymbolId, symbol: SymbolId) -> TypeId {
        let key = match value {
            LiteralValue::String(a) => (enumeration, true, u64::from(a)),
            LiteralValue::Number(n) => {
                let bits = if n == 0.0 { 0 } else if n.is_nan() { f64::NAN.to_bits() } else { n.to_bits() };
                (enumeration, false, bits)
            }
            LiteralValue::BigInt(..) => unreachable!("enum members are not bigints"),
        };
        if let Some(&t) = self.enum_literal_types.get(&key) {
            return t;
        }
        let kind = if matches!(value, LiteralValue::String(_)) { tf::STRING_LITERAL } else { tf::NUMBER_LITERAL };
        let t = self.create_literal_type(tf::ENUM_LITERAL | kind, value, symbol, 0);
        self.enum_literal_types.insert(key, t);
        t
    }

    pub(crate) fn check_enum_declaration(&mut self, node: Node) {
        self.check_grammar_modifiers(node);
        let name = self.name(node);
        self.check_collisions_for_declaration_name(node, name);
        self.check_exports_on_merged_declarations(node);
        for member in self.elements(node, F::Members) {
            self.check_source_element(member);
        }
        if self.program.options.erasable_syntax_only && self.node_flags(node) & node_flags::AMBIENT == 0 {
            self.error(node, d::This_syntax_is_not_allowed_when_erasableSyntaxOnly_is_enabled, &[]);
        }
        self.compute_enum_member_values(node);
        let symbol = self.get_symbol_of_declaration(node);
        if node != self.get_declaration_of_kind(symbol, k::ENUM_DECLARATION) {
            return;
        }
        let declarations = self.symbol(symbol).declarations.clone();
        if declarations.len() > 1 {
            let is_const = u::is_enum_const(self.tree(node), node.id);
            for &declaration in &declarations {
                if self.kind(declaration) == k::ENUM_DECLARATION
                    && u::is_enum_const(self.tree(declaration), declaration.id) != is_const
                {
                    let name = self.name_of_declaration(declaration);
                    self.error(name, d::Enum_declarations_must_all_be_const_or_non_const, &[]);
                }
            }
        }
        let mut seen_missing = false;
        for &declaration in &declarations {
            if self.kind(declaration) != k::ENUM_DECLARATION {
                continue;
            }
            let Some(&first) = self.elements(declaration, F::Members).first() else { continue };
            if self.initializer(first).is_none() {
                if seen_missing {
                    let name = self.name(first);
                    self.error(
                        name,
                        d::In_an_enum_with_multiple_declarations_only_one_declaration_can_omit_an_initializer_for_its_first_enum_element,
                        &[],
                    );
                } else {
                    seen_missing = true;
                }
            }
        }
    }
}
