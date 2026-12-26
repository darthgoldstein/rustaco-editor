//! Questions about the syntax tree that the binder and the checker ask, ported from TypeScript's
//! `utilities.ts` and `utilitiesPublic.ts`. A tree given to these functions has its parents set.

use crate::ast::{bits, flags, NodeId, Tree};
use crate::chars;
use crate::kind as k;
use crate::scanner::{is_keyword, string_to_token, Scanner};
use crate::schema::F;

/// ModifierFlags
pub mod modifier {
    pub const PUBLIC: u32 = 1;
    pub const PRIVATE: u32 = 2;
    pub const PROTECTED: u32 = 4;
    pub const READONLY: u32 = 8;
    pub const OVERRIDE: u32 = 16;
    pub const EXPORT: u32 = 32;
    pub const ABSTRACT: u32 = 64;
    pub const AMBIENT: u32 = 128;
    pub const STATIC: u32 = 256;
    pub const ACCESSOR: u32 = 512;
    pub const ASYNC: u32 = 1024;
    pub const DEFAULT: u32 = 2048;
    pub const CONST: u32 = 4096;
    pub const IN: u32 = 8192;
    pub const OUT: u32 = 16384;
    pub const DECORATOR: u32 = 32768;
    pub const DEPRECATED: u32 = 65536;
    pub const PARAMETER_PROPERTY: u32 = PUBLIC | PRIVATE | PROTECTED | READONLY | OVERRIDE;
}

/// `SyntaxKind.LastToken`: the kinds up to this one are tokens.
pub const LAST_TOKEN: u16 = k::DEFER_KEYWORD;

/// The script kinds of JavaScript and TypeScript files.
pub const SCRIPT_KIND_JS: u8 = 1;
pub const SCRIPT_KIND_JSX: u8 = 2;
pub const SCRIPT_KIND_TSX: u8 = 4;
pub const SCRIPT_KIND_JSON: u8 = 6;

/// `languageVariant` is JSX.
pub fn is_jsx_variant(script_kind: u8) -> bool {
    matches!(script_kind, SCRIPT_KIND_TSX | SCRIPT_KIND_JSX | SCRIPT_KIND_JS | SCRIPT_KIND_JSON)
}

// ---- names ---------------------------------------------------------------------------------

pub fn is_identifier(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::IDENTIFIER
}

/// `__String` of a property name's text: names that start with two underscores get a third.
pub fn escape_leading_underscores(text: &[u16]) -> Vec<u16> {
    let underscore = u16::from(b'_');
    let mut out = Vec::with_capacity(text.len() + 1);
    if text.len() >= 2 && text[0] == underscore && text[1] == underscore {
        out.push(underscore);
    }
    out.extend_from_slice(text);
    out
}

pub fn text_is(text: &[u16], s: &str) -> bool {
    text.iter().copied().eq(s.encode_utf16())
}

pub fn is_string_literal_like(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
}

pub fn is_string_or_numeric_literal_like(tree: &Tree, node: NodeId) -> bool {
    is_string_literal_like(tree, node) || tree.kind(node) == k::NUMERIC_LITERAL
}

pub fn is_property_name_literal(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::IDENTIFIER | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL)
}

pub fn is_member_name(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::IDENTIFIER | k::PRIVATE_IDENTIFIER)
}

/// `getEscapedTextOfJsxNamespacedName`
pub fn jsx_namespaced_name_text(tree: &Tree, node: NodeId) -> Vec<u16> {
    let mut out = tree.text(tree.child(node, F::Namespace)).to_vec();
    out.push(u16::from(b':'));
    out.extend_from_slice(tree.text(tree.child(node, F::Name)));
    out
}

/// `getTextOfIdentifierOrLiteral`
pub fn text_of_identifier_or_literal(tree: &Tree, node: NodeId) -> Vec<u16> {
    if tree.kind(node) == k::JSX_NAMESPACED_NAME {
        jsx_namespaced_name_text(tree, node)
    } else {
        tree.text(node).to_vec()
    }
}

/// `getEscapedTextOfIdentifierOrLiteral`
pub fn escaped_text_of_identifier_or_literal(tree: &Tree, node: NodeId) -> Vec<u16> {
    match tree.kind(node) {
        k::IDENTIFIER | k::PRIVATE_IDENTIFIER => tree.text(node).to_vec(),
        k::JSX_NAMESPACED_NAME => jsx_namespaced_name_text(tree, node),
        _ => escape_leading_underscores(tree.text(node)),
    }
}

pub fn identifier_to_keyword_kind(tree: &Tree, node: NodeId) -> Option<u16> {
    string_to_token(tree.text(node)).filter(|&t| is_keyword(t))
}

// ---- expressions ---------------------------------------------------------------------------

pub fn skip_partially_emitted(tree: &Tree, mut node: NodeId) -> NodeId {
    while tree.kind(node) == k::PARTIALLY_EMITTED_EXPRESSION {
        node = tree.child(node, F::Expression);
    }
    node
}

pub fn is_left_hand_side_expression_kind(kind: u16) -> bool {
    matches!(
        kind,
        k::PROPERTY_ACCESS_EXPRESSION
            | k::ELEMENT_ACCESS_EXPRESSION
            | k::NEW_EXPRESSION
            | k::CALL_EXPRESSION
            | k::JSX_ELEMENT
            | k::JSX_SELF_CLOSING_ELEMENT
            | k::JSX_FRAGMENT
            | k::TAGGED_TEMPLATE_EXPRESSION
            | k::ARRAY_LITERAL_EXPRESSION
            | k::PARENTHESIZED_EXPRESSION
            | k::OBJECT_LITERAL_EXPRESSION
            | k::CLASS_EXPRESSION
            | k::FUNCTION_EXPRESSION
            | k::IDENTIFIER
            | k::PRIVATE_IDENTIFIER
            | k::REGULAR_EXPRESSION_LITERAL
            | k::NUMERIC_LITERAL
            | k::BIG_INT_LITERAL
            | k::STRING_LITERAL
            | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::TEMPLATE_EXPRESSION
            | k::FALSE_KEYWORD
            | k::NULL_KEYWORD
            | k::THIS_KEYWORD
            | k::TRUE_KEYWORD
            | k::SUPER_KEYWORD
            | k::NON_NULL_EXPRESSION
            | k::EXPRESSION_WITH_TYPE_ARGUMENTS
            | k::META_PROPERTY
            | k::IMPORT_KEYWORD
            | k::MISSING_DECLARATION
    )
}

pub fn is_expression_kind(kind: u16) -> bool {
    matches!(
        kind,
        k::CONDITIONAL_EXPRESSION
            | k::YIELD_EXPRESSION
            | k::ARROW_FUNCTION
            | k::BINARY_EXPRESSION
            | k::SPREAD_ELEMENT
            | k::AS_EXPRESSION
            | k::OMITTED_EXPRESSION
            | k::COMMA_LIST_EXPRESSION
            | k::PARTIALLY_EMITTED_EXPRESSION
            | k::SATISFIES_EXPRESSION
            | k::PREFIX_UNARY_EXPRESSION
            | k::POSTFIX_UNARY_EXPRESSION
            | k::DELETE_EXPRESSION
            | k::TYPE_OF_EXPRESSION
            | k::VOID_EXPRESSION
            | k::AWAIT_EXPRESSION
            | k::TYPE_ASSERTION_EXPRESSION
    ) || is_left_hand_side_expression_kind(kind)
}

/// `isExpression`
pub fn is_expression(tree: &Tree, node: NodeId) -> bool {
    is_expression_kind(tree.kind(skip_partially_emitted(tree, node)))
}

pub fn is_left_hand_side_expression(tree: &Tree, node: NodeId) -> bool {
    is_left_hand_side_expression_kind(tree.kind(skip_partially_emitted(tree, node)))
}

pub fn is_assignment_operator(token: u16) -> bool {
    (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&token)
}

pub fn is_logical_or_coalescing_binary_operator(token: u16) -> bool {
    matches!(token, k::AMPERSAND_AMPERSAND_TOKEN | k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN)
}

pub fn is_logical_or_coalescing_assignment_operator(token: u16) -> bool {
    matches!(token, k::BAR_BAR_EQUALS_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN)
}

/// The operator of a binary expression.
pub fn binary_operator(tree: &Tree, node: NodeId) -> u16 {
    tree.kind(tree.child(node, F::OperatorToken))
}

pub fn is_binary(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::BINARY_EXPRESSION
}

pub fn is_assignment_expression(tree: &Tree, node: NodeId, exclude_compound: bool) -> bool {
    is_binary(tree, node) && {
        let op = binary_operator(tree, node);
        (if exclude_compound { op == k::EQUALS_TOKEN } else { is_assignment_operator(op) })
            && is_left_hand_side_expression(tree, tree.child(node, F::Left))
    }
}

pub fn right_most_assigned_expression(tree: &Tree, mut node: NodeId) -> NodeId {
    while is_assignment_expression(tree, node, true) {
        node = tree.child(node, F::Right);
    }
    node
}

pub fn is_destructuring_assignment(tree: &Tree, node: NodeId) -> bool {
    is_assignment_expression(tree, node, true)
        && matches!(tree.kind(tree.child(node, F::Left)), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION)
}

pub fn is_access_expression(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
}

/// `isJSDocTypeAssertion`
pub fn is_js_doc_type_assertion(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::PARENTHESIZED_EXPRESSION && is_in_js_file(tree, node) && js_doc_type_tag(tree, node) != 0
}

/// `skipParentheses`
pub fn skip_parentheses(tree: &Tree, mut node: NodeId) -> NodeId {
    while tree.kind(node) == k::PARENTHESIZED_EXPRESSION {
        node = tree.child(node, F::Expression);
    }
    node
}

pub fn is_optional_chain(tree: &Tree, node: NodeId) -> bool {
    tree.flags(node) & flags::OPTIONAL_CHAIN != 0
        && matches!(
            tree.kind(node),
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::CALL_EXPRESSION | k::NON_NULL_EXPRESSION
        )
}

pub fn is_optional_chain_root(tree: &Tree, node: NodeId) -> bool {
    is_optional_chain(tree, node) && tree.kind(node) != k::NON_NULL_EXPRESSION && tree.child(node, F::QuestionDotToken) != 0
}

pub fn is_expression_of_optional_chain_root(tree: &Tree, node: NodeId) -> bool {
    let parent = tree.node(node).parent;
    is_optional_chain_root(tree, parent) && tree.child(parent, F::Expression) == node
}

pub fn is_outermost_optional_chain(tree: &Tree, node: NodeId) -> bool {
    let parent = tree.node(node).parent;
    !is_optional_chain(tree, parent) || is_optional_chain_root(tree, parent) || node != tree.child(parent, F::Expression)
}

pub fn is_nullish_coalesce(tree: &Tree, node: NodeId) -> bool {
    is_binary(tree, node) && binary_operator(tree, node) == k::QUESTION_QUESTION_TOKEN
}

pub fn is_dotted_name(tree: &Tree, node: NodeId) -> bool {
    match tree.kind(node) {
        k::IDENTIFIER | k::THIS_KEYWORD | k::SUPER_KEYWORD | k::META_PROPERTY => true,
        k::PROPERTY_ACCESS_EXPRESSION | k::PARENTHESIZED_EXPRESSION => is_dotted_name(tree, tree.child(node, F::Expression)),
        _ => false,
    }
}

pub fn is_property_access_entity_name_expression(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::PROPERTY_ACCESS_EXPRESSION
        && is_identifier(tree, tree.child(node, F::Name))
        && is_entity_name_expression(tree, tree.child(node, F::Expression))
}

pub fn is_entity_name_expression(tree: &Tree, node: NodeId) -> bool {
    is_identifier(tree, node) || is_property_access_entity_name_expression(tree, node)
}

pub fn is_prologue_directive(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::EXPRESSION_STATEMENT && tree.kind(tree.child(node, F::Expression)) == k::STRING_LITERAL
}

pub fn is_signed_numeric_literal(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::PREFIX_UNARY_EXPRESSION
        && matches!(tree.node(node).aux as u16, k::PLUS_TOKEN | k::MINUS_TOKEN)
        && tree.kind(tree.child(node, F::Operand)) == k::NUMERIC_LITERAL
}

pub fn is_import_call(tree: &Tree, node: NodeId) -> bool {
    if tree.kind(node) != k::CALL_EXPRESSION {
        return false;
    }
    let e = tree.child(node, F::Expression);
    tree.kind(e) == k::IMPORT_KEYWORD
        || (tree.kind(e) == k::META_PROPERTY
            && tree.node(e).aux == u32::from(k::IMPORT_KEYWORD)
            && text_is(tree.text(tree.child(e, F::Name)), "defer"))
}

/// The target of an assignment `node` is part of, or 0.
pub fn assignment_target(tree: &Tree, mut node: NodeId) -> NodeId {
    let mut parent = tree.node(node).parent;
    loop {
        match tree.kind(parent) {
            k::BINARY_EXPRESSION => {
                let op = binary_operator(tree, parent);
                return if is_assignment_operator(op) && tree.child(parent, F::Left) == node { parent } else { 0 };
            }
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => {
                let op = tree.node(parent).aux as u16;
                return if matches!(op, k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) { parent } else { 0 };
            }
            k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => {
                return if tree.child(parent, F::Initializer) == node { parent } else { 0 };
            }
            k::PARENTHESIZED_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION | k::SPREAD_ELEMENT | k::NON_NULL_EXPRESSION => node = parent,
            k::SPREAD_ASSIGNMENT => node = tree.node(parent).parent,
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                if tree.child(parent, F::Name) != node {
                    return 0;
                }
                node = tree.node(parent).parent;
            }
            k::PROPERTY_ASSIGNMENT => {
                if tree.child(parent, F::Name) == node {
                    return 0;
                }
                node = tree.node(parent).parent;
            }
            _ => return 0,
        }
        parent = tree.node(node).parent;
    }
}

// ---- kinds of nodes ------------------------------------------------------------------------

pub fn is_function_like_declaration_kind(kind: u16) -> bool {
    matches!(
        kind,
        k::FUNCTION_DECLARATION
            | k::METHOD_DECLARATION
            | k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION
    )
}

pub fn is_function_like_kind(kind: u16) -> bool {
    matches!(
        kind,
        k::METHOD_SIGNATURE
            | k::CALL_SIGNATURE
            | k::JS_DOC_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::INDEX_SIGNATURE
            | k::FUNCTION_TYPE
            | k::JS_DOC_FUNCTION_TYPE
            | k::CONSTRUCTOR_TYPE
    ) || is_function_like_declaration_kind(kind)
}

pub fn is_function_like(tree: &Tree, node: NodeId) -> bool {
    node != 0 && is_function_like_kind(tree.kind(node))
}

pub fn is_function_like_or_class_static_block(tree: &Tree, node: NodeId) -> bool {
    node != 0 && (is_function_like_kind(tree.kind(node)) || tree.kind(node) == k::CLASS_STATIC_BLOCK_DECLARATION)
}

pub fn is_class_like(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::CLASS_DECLARATION | k::CLASS_EXPRESSION)
}

pub fn is_class_element_kind(kind: u16) -> bool {
    matches!(
        kind,
        k::CONSTRUCTOR
            | k::PROPERTY_DECLARATION
            | k::METHOD_DECLARATION
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::INDEX_SIGNATURE
            | k::CLASS_STATIC_BLOCK_DECLARATION
            | k::SEMICOLON_CLASS_ELEMENT
    )
}

pub fn is_binding_pattern(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN)
}

pub fn is_statement_kind_but_not_declaration(kind: u16) -> bool {
    matches!(
        kind,
        k::BREAK_STATEMENT
            | k::CONTINUE_STATEMENT
            | k::DEBUGGER_STATEMENT
            | k::DO_STATEMENT
            | k::EXPRESSION_STATEMENT
            | k::EMPTY_STATEMENT
            | k::FOR_IN_STATEMENT
            | k::FOR_OF_STATEMENT
            | k::FOR_STATEMENT
            | k::IF_STATEMENT
            | k::LABELED_STATEMENT
            | k::RETURN_STATEMENT
            | k::SWITCH_STATEMENT
            | k::THROW_STATEMENT
            | k::TRY_STATEMENT
            | k::VARIABLE_STATEMENT
            | k::WHILE_STATEMENT
            | k::WITH_STATEMENT
            | k::NOT_EMITTED_STATEMENT
    )
}

pub fn is_declaration_statement_kind(kind: u16) -> bool {
    matches!(
        kind,
        k::FUNCTION_DECLARATION
            | k::MISSING_DECLARATION
            | k::CLASS_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::ENUM_DECLARATION
            | k::MODULE_DECLARATION
            | k::IMPORT_DECLARATION
            | k::IMPORT_EQUALS_DECLARATION
            | k::EXPORT_DECLARATION
            | k::EXPORT_ASSIGNMENT
            | k::NAMESPACE_EXPORT_DECLARATION
    )
}

/// `isBlockStatement`: a block that is a statement of its own.
pub fn is_block_statement(tree: &Tree, node: NodeId) -> bool {
    if tree.kind(node) != k::BLOCK {
        return false;
    }
    let parent = tree.node(node).parent;
    if parent != 0 && matches!(tree.kind(parent), k::TRY_STATEMENT | k::CATCH_CLAUSE) {
        return false;
    }
    !is_function_like(tree, parent)
}

pub fn is_statement(tree: &Tree, node: NodeId) -> bool {
    let kind = tree.kind(node);
    is_statement_kind_but_not_declaration(kind) || is_declaration_statement_kind(kind) || is_block_statement(tree, node)
}

pub fn is_declaration_kind(kind: u16) -> bool {
    matches!(
        kind,
        k::ARROW_FUNCTION
            | k::BINDING_ELEMENT
            | k::CLASS_DECLARATION
            | k::CLASS_EXPRESSION
            | k::CLASS_STATIC_BLOCK_DECLARATION
            | k::CONSTRUCTOR
            | k::ENUM_DECLARATION
            | k::ENUM_MEMBER
            | k::EXPORT_SPECIFIER
            | k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::GET_ACCESSOR
            | k::IMPORT_CLAUSE
            | k::IMPORT_EQUALS_DECLARATION
            | k::IMPORT_SPECIFIER
            | k::INTERFACE_DECLARATION
            | k::JSX_ATTRIBUTE
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::MODULE_DECLARATION
            | k::NAMESPACE_EXPORT_DECLARATION
            | k::NAMESPACE_IMPORT
            | k::NAMESPACE_EXPORT
            | k::PARAMETER
            | k::PROPERTY_ASSIGNMENT
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::SET_ACCESSOR
            | k::SHORTHAND_PROPERTY_ASSIGNMENT
            | k::TYPE_ALIAS_DECLARATION
            | k::TYPE_PARAMETER
            | k::VARIABLE_DECLARATION
            | k::JS_DOC_TYPEDEF_TAG
            | k::JS_DOC_CALLBACK_TAG
            | k::JS_DOC_PROPERTY_TAG
            | k::NAMED_TUPLE_MEMBER
    )
}

pub fn is_declaration(tree: &Tree, node: NodeId) -> bool {
    if tree.kind(node) == k::TYPE_PARAMETER {
        let parent = tree.node(node).parent;
        return (parent != 0 && tree.kind(parent) != k::JS_DOC_TEMPLATE_TAG) || is_in_js_file(tree, node);
    }
    is_declaration_kind(tree.kind(node))
}

pub fn is_js_doc_type_alias(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG)
}

pub fn is_js_doc_node_kind(kind: u16) -> bool {
    (k::JS_DOC_TYPE_EXPRESSION..=k::JS_DOC_IMPORT_TAG).contains(&kind)
}

pub fn is_js_doc_link_like(kind: u16) -> bool {
    matches!(kind, k::JS_DOC_LINK | k::JS_DOC_LINK_CODE | k::JS_DOC_LINK_PLAIN)
}

pub fn can_have_locals(kind: u16) -> bool {
    matches!(
        kind,
        k::ARROW_FUNCTION
            | k::BLOCK
            | k::CALL_SIGNATURE
            | k::CASE_BLOCK
            | k::CATCH_CLAUSE
            | k::CLASS_STATIC_BLOCK_DECLARATION
            | k::CONDITIONAL_TYPE
            | k::CONSTRUCTOR
            | k::CONSTRUCTOR_TYPE
            | k::CONSTRUCT_SIGNATURE
            | k::FOR_STATEMENT
            | k::FOR_IN_STATEMENT
            | k::FOR_OF_STATEMENT
            | k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::FUNCTION_TYPE
            | k::GET_ACCESSOR
            | k::INDEX_SIGNATURE
            | k::JS_DOC_CALLBACK_TAG
            | k::JS_DOC_ENUM_TAG
            | k::JS_DOC_FUNCTION_TYPE
            | k::JS_DOC_SIGNATURE
            | k::JS_DOC_TYPEDEF_TAG
            | k::MAPPED_TYPE
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::MODULE_DECLARATION
            | k::SET_ACCESSOR
            | k::SOURCE_FILE
            | k::TYPE_ALIAS_DECLARATION
    )
}

pub fn is_block_scope(tree: &Tree, node: NodeId, parent: NodeId) -> bool {
    match tree.kind(node) {
        k::SOURCE_FILE
        | k::CASE_BLOCK
        | k::CATCH_CLAUSE
        | k::MODULE_DECLARATION
        | k::FOR_STATEMENT
        | k::FOR_IN_STATEMENT
        | k::FOR_OF_STATEMENT
        | k::CONSTRUCTOR
        | k::METHOD_DECLARATION
        | k::GET_ACCESSOR
        | k::SET_ACCESSOR
        | k::FUNCTION_DECLARATION
        | k::FUNCTION_EXPRESSION
        | k::ARROW_FUNCTION
        | k::PROPERTY_DECLARATION
        | k::CLASS_STATIC_BLOCK_DECLARATION => true,
        k::BLOCK => !is_function_like_or_class_static_block(tree, parent),
        _ => false,
    }
}

pub fn find_ancestor(tree: &Tree, mut node: NodeId, mut found: impl FnMut(NodeId) -> bool) -> NodeId {
    while node != 0 {
        if found(node) {
            return node;
        }
        node = tree.node(node).parent;
    }
    0
}

// ---- modifiers -----------------------------------------------------------------------------

pub fn modifier_to_flag(token: u16) -> u32 {
    use modifier::*;
    match token {
        k::STATIC_KEYWORD => STATIC,
        k::PUBLIC_KEYWORD => PUBLIC,
        k::PROTECTED_KEYWORD => PROTECTED,
        k::PRIVATE_KEYWORD => PRIVATE,
        k::ABSTRACT_KEYWORD => ABSTRACT,
        k::ACCESSOR_KEYWORD => ACCESSOR,
        k::EXPORT_KEYWORD => EXPORT,
        k::DECLARE_KEYWORD => AMBIENT,
        k::CONST_KEYWORD => CONST,
        k::DEFAULT_KEYWORD => DEFAULT,
        k::ASYNC_KEYWORD => ASYNC,
        k::READONLY_KEYWORD => READONLY,
        k::OVERRIDE_KEYWORD => OVERRIDE,
        k::IN_KEYWORD => IN,
        k::OUT_KEYWORD => OUT,
        k::DECORATOR => DECORATOR,
        _ => 0,
    }
}

pub fn can_have_modifiers(kind: u16) -> bool {
    matches!(
        kind,
        k::TYPE_PARAMETER
            | k::PARAMETER
            | k::PROPERTY_SIGNATURE
            | k::PROPERTY_DECLARATION
            | k::METHOD_SIGNATURE
            | k::METHOD_DECLARATION
            | k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::INDEX_SIGNATURE
            | k::CONSTRUCTOR_TYPE
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION
            | k::CLASS_EXPRESSION
            | k::VARIABLE_STATEMENT
            | k::FUNCTION_DECLARATION
            | k::CLASS_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::ENUM_DECLARATION
            | k::MODULE_DECLARATION
            | k::IMPORT_EQUALS_DECLARATION
            | k::IMPORT_DECLARATION
            | k::EXPORT_ASSIGNMENT
            | k::EXPORT_DECLARATION
    )
}

/// `getSyntacticModifierFlags`
pub fn syntactic_modifier_flags(tree: &Tree, node: NodeId) -> u32 {
    let n = tree.node(node);
    if n.kind <= LAST_TOKEN {
        return 0;
    }
    let mut out = 0;
    if can_have_modifiers(n.kind) {
        for &m in tree.elements(node, F::Modifiers) {
            out |= modifier_to_flag(tree.kind(m));
        }
    }
    if n.flags & flags::NESTED_NAMESPACE != 0 || (n.kind == k::IDENTIFIER && n.flags & flags::IDENTIFIER_IS_IN_JSDOC_NAMESPACE != 0) {
        out |= modifier::EXPORT;
    }
    out
}

pub fn has_syntactic_modifier(tree: &Tree, node: NodeId, mask: u32) -> bool {
    syntactic_modifier_flags(tree, node) & mask != 0
}

/// `getEffectiveModifierFlags`: in JavaScript files the JSDoc tags add to the modifiers.
pub fn effective_modifier_flags(tree: &Tree, node: NodeId) -> u32 {
    let n = tree.node(node);
    if n.kind <= LAST_TOKEN {
        return 0;
    }
    let mut out = syntactic_modifier_flags(tree, node);
    if is_in_js_file(tree, node) && n.parent != 0 && n.kind != k::PARAMETER {
        for tag in js_doc_tags(tree, node) {
            match tree.kind(tag) {
                k::JS_DOC_PUBLIC_TAG => out |= modifier::PUBLIC,
                k::JS_DOC_PRIVATE_TAG => out |= modifier::PRIVATE,
                k::JS_DOC_PROTECTED_TAG => out |= modifier::PROTECTED,
                k::JS_DOC_READONLY_TAG => out |= modifier::READONLY,
                k::JS_DOC_OVERRIDE_TAG => out |= modifier::OVERRIDE,
                _ => {}
            }
        }
    }
    out
}

fn walk_up_binding_elements_and_patterns(tree: &Tree, binding: NodeId) -> NodeId {
    let mut node = tree.node(binding).parent;
    while tree.kind(tree.node(node).parent) == k::BINDING_ELEMENT {
        node = tree.node(tree.node(node).parent).parent;
    }
    tree.node(node).parent
}

fn combined_flags(tree: &Tree, mut node: NodeId, get: fn(&Tree, NodeId) -> u32) -> u32 {
    if tree.kind(node) == k::BINDING_ELEMENT {
        node = walk_up_binding_elements_and_patterns(tree, node);
    }
    let mut out = get(tree, node);
    if tree.kind(node) == k::VARIABLE_DECLARATION {
        node = tree.node(node).parent;
    }
    if node != 0 && tree.kind(node) == k::VARIABLE_DECLARATION_LIST {
        out |= get(tree, node);
        node = tree.node(node).parent;
    }
    if node != 0 && tree.kind(node) == k::VARIABLE_STATEMENT {
        out |= get(tree, node);
    }
    out
}

pub fn combined_modifier_flags(tree: &Tree, node: NodeId) -> u32 {
    combined_flags(tree, node, effective_modifier_flags)
}

pub fn combined_node_flags(tree: &Tree, node: NodeId) -> u32 {
    combined_flags(tree, node, |tree, node| tree.flags(node))
}

pub fn is_enum_const(tree: &Tree, node: NodeId) -> bool {
    combined_modifier_flags(tree, node) & modifier::CONST != 0
}

pub fn is_in_js_file(tree: &Tree, node: NodeId) -> bool {
    node != 0 && tree.flags(node) & flags::JAVASCRIPT_FILE != 0
}

pub fn is_global_scope_augmentation(tree: &Tree, node: NodeId) -> bool {
    tree.flags(node) & flags::GLOBAL_AUGMENTATION != 0
}

pub fn is_ambient_module(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::MODULE_DECLARATION
        && (tree.kind(tree.child(node, F::Name)) == k::STRING_LITERAL || is_global_scope_augmentation(tree, node))
}

/// `isModuleAugmentationExternal`; `external` says whether a source file is an external module.
pub fn is_module_augmentation_external(tree: &Tree, node: NodeId, external: bool) -> bool {
    let parent = tree.node(node).parent;
    match tree.kind(parent) {
        k::SOURCE_FILE => external,
        k::MODULE_BLOCK => {
            let module = tree.node(parent).parent;
            is_ambient_module(tree, module) && tree.kind(tree.node(module).parent) == k::SOURCE_FILE && !external
        }
        _ => false,
    }
}

pub fn is_static(tree: &Tree, node: NodeId) -> bool {
    (is_class_element_kind(tree.kind(node)) && has_syntactic_modifier(tree, node, modifier::STATIC))
        || tree.kind(node) == k::CLASS_STATIC_BLOCK_DECLARATION
}

pub fn is_parameter_property_declaration(tree: &Tree, node: NodeId, parent: NodeId) -> bool {
    tree.kind(node) == k::PARAMETER
        && has_syntactic_modifier(tree, node, modifier::PARAMETER_PROPERTY)
        && tree.kind(parent) == k::CONSTRUCTOR
}

pub fn root_declaration(tree: &Tree, mut node: NodeId) -> NodeId {
    while tree.kind(node) == k::BINDING_ELEMENT {
        node = tree.node(tree.node(node).parent).parent;
    }
    node
}

pub fn is_catch_clause_variable(tree: &Tree, declaration: NodeId) -> bool {
    let node = root_declaration(tree, declaration);
    tree.kind(node) == k::VARIABLE_DECLARATION && tree.kind(tree.node(node).parent) == k::CATCH_CLAUSE
}

pub fn is_block_or_catch_scoped(tree: &Tree, declaration: NodeId) -> bool {
    combined_node_flags(tree, declaration) & flags::BLOCK_SCOPED != 0 || is_catch_clause_variable(tree, declaration)
}

pub fn is_part_of_parameter_declaration(tree: &Tree, node: NodeId) -> bool {
    tree.kind(root_declaration(tree, node)) == k::PARAMETER
}

pub fn is_async_function(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::METHOD_DECLARATION)
        && tree.child(node, F::Body) != 0
        && tree.child(node, F::AsteriskToken) == 0
        && has_syntactic_modifier(tree, node, modifier::ASYNC)
}

pub fn is_object_literal_method(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::METHOD_DECLARATION && tree.kind(tree.node(node).parent) == k::OBJECT_LITERAL_EXPRESSION
}

pub fn is_object_literal_or_class_expression_method_or_accessor(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
        && matches!(tree.kind(tree.node(node).parent), k::OBJECT_LITERAL_EXPRESSION | k::CLASS_EXPRESSION)
}

pub fn containing_function(tree: &Tree, node: NodeId) -> NodeId {
    let mut current = tree.node(node).parent;
    while current != 0 && !is_function_like(tree, current) {
        current = tree.node(current).parent;
    }
    current
}

/// `OuterExpressionKinds`
pub mod outer {
    pub const PARENTHESES: u32 = 1;
    pub const TYPE_ASSERTIONS: u32 = 2;
    pub const NON_NULL_ASSERTIONS: u32 = 4;
    pub const PARTIALLY_EMITTED: u32 = 8;
    pub const EXPRESSIONS_WITH_TYPE_ARGUMENTS: u32 = 16;
    pub const SATISFIES: u32 = 32;
    pub const ASSERTIONS: u32 = TYPE_ASSERTIONS | NON_NULL_ASSERTIONS | SATISFIES;
    pub const ALL: u32 = 63;
    pub const EXCLUDE_JSDOC_TYPE_ASSERTION: u32 = 1 << 31;
}

/// `skipOuterExpressions`
pub fn skip_outer_expressions(tree: &Tree, mut node: NodeId, kinds: u32) -> NodeId {
    loop {
        let skips = match tree.kind(node) {
            k::PARENTHESIZED_EXPRESSION => {
                kinds & outer::PARENTHESES != 0
                    && !(kinds & outer::EXCLUDE_JSDOC_TYPE_ASSERTION != 0 && is_js_doc_type_assertion(tree, node))
            }
            k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION => kinds & outer::TYPE_ASSERTIONS != 0,
            k::SATISFIES_EXPRESSION => kinds & (outer::TYPE_ASSERTIONS | outer::SATISFIES) != 0,
            k::EXPRESSION_WITH_TYPE_ARGUMENTS => kinds & outer::EXPRESSIONS_WITH_TYPE_ARGUMENTS != 0,
            k::NON_NULL_EXPRESSION => kinds & outer::NON_NULL_ASSERTIONS != 0,
            k::PARTIALLY_EMITTED_EXPRESSION => kinds & outer::PARTIALLY_EMITTED != 0,
            _ => false,
        };
        if !skips {
            return node;
        }
        node = tree.child(node, F::Expression);
    }
}

pub fn containing_class(tree: &Tree, node: NodeId) -> NodeId {
    find_ancestor(tree, tree.node(node).parent, |n| is_class_like(tree, n))
}

/// `getThisContainer`
pub fn this_container(tree: &Tree, mut node: NodeId, include_arrow_functions: bool, include_class_computed_name: bool) -> NodeId {
    loop {
        node = tree.node(node).parent;
        if node == 0 {
            return 0;
        }
        match tree.kind(node) {
            k::COMPUTED_PROPERTY_NAME => {
                let grandparent = tree.node(tree.node(node).parent).parent;
                if include_class_computed_name && is_class_like(tree, grandparent) {
                    return node;
                }
                node = grandparent;
            }
            k::DECORATOR => {
                let parent = tree.node(node).parent;
                if tree.kind(parent) == k::PARAMETER && is_class_element_kind(tree.kind(tree.node(parent).parent)) {
                    node = tree.node(parent).parent;
                } else if is_class_element_kind(tree.kind(parent)) {
                    node = parent;
                }
            }
            k::ARROW_FUNCTION => {
                if include_arrow_functions {
                    return node;
                }
            }
            k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::MODULE_DECLARATION
            | k::CLASS_STATIC_BLOCK_DECLARATION
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::CALL_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::INDEX_SIGNATURE
            | k::ENUM_DECLARATION
            | k::SOURCE_FILE => return node,
            _ => {}
        }
    }
}

pub fn immediately_invoked_function_expression(tree: &Tree, func: NodeId) -> NodeId {
    if matches!(tree.kind(func), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
        let mut previous = func;
        let mut parent = tree.node(func).parent;
        while tree.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            previous = parent;
            parent = tree.node(parent).parent;
        }
        if tree.kind(parent) == k::CALL_EXPRESSION && tree.child(parent, F::Expression) == previous {
            return parent;
        }
    }
    0
}

// ---- type positions ------------------------------------------------------------------------

fn is_heritage_clause(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::HERITAGE_CLAUSE
}

fn is_expression_with_type_arguments_in_class_extends_clause(tree: &Tree, node: NodeId) -> bool {
    let clause = tree.node(node).parent;
    tree.kind(node) == k::EXPRESSION_WITH_TYPE_ARGUMENTS
        && tree.kind(clause) == k::HERITAGE_CLAUSE
        && tree.node(clause).aux == u32::from(k::EXTENDS_KEYWORD)
        && is_class_like(tree, tree.node(clause).parent)
}

fn is_part_of_type_expression_with_type_arguments(tree: &Tree, node: NodeId) -> bool {
    let parent = tree.node(node).parent;
    matches!(tree.kind(parent), k::JS_DOC_IMPLEMENTS_TAG | k::JS_DOC_AUGMENTS_TAG)
        || (is_heritage_clause(tree, parent) && !is_expression_with_type_arguments_in_class_extends_clause(tree, node))
}

/// `isPartOfTypeNode`
pub fn is_part_of_type_node(tree: &Tree, mut node: NodeId) -> bool {
    let kind = tree.kind(node);
    if (k::TYPE_PREDICATE..=k::IMPORT_TYPE).contains(&kind) {
        return true;
    }
    match kind {
        k::ANY_KEYWORD
        | k::UNKNOWN_KEYWORD
        | k::NUMBER_KEYWORD
        | k::BIG_INT_KEYWORD
        | k::STRING_KEYWORD
        | k::BOOLEAN_KEYWORD
        | k::SYMBOL_KEYWORD
        | k::OBJECT_KEYWORD
        | k::UNDEFINED_KEYWORD
        | k::NULL_KEYWORD
        | k::NEVER_KEYWORD => true,
        k::VOID_KEYWORD => tree.kind(tree.node(node).parent) != k::VOID_EXPRESSION,
        k::EXPRESSION_WITH_TYPE_ARGUMENTS => is_part_of_type_expression_with_type_arguments(tree, node),
        k::TYPE_PARAMETER => matches!(tree.kind(tree.node(node).parent), k::MAPPED_TYPE | k::INFER_TYPE),
        k::IDENTIFIER | k::QUALIFIED_NAME | k::PROPERTY_ACCESS_EXPRESSION | k::THIS_KEYWORD => {
            if kind == k::IDENTIFIER {
                let parent = tree.node(node).parent;
                if (tree.kind(parent) == k::QUALIFIED_NAME && tree.child(parent, F::Right) == node)
                    || (tree.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION && tree.child(parent, F::Name) == node)
                {
                    node = parent;
                }
            }
            let parent = tree.node(node).parent;
            let parent_kind = tree.kind(parent);
            if parent_kind == k::TYPE_QUERY {
                return false;
            }
            if parent_kind == k::IMPORT_TYPE {
                return tree.node(parent).bits & bits::TYPE_OF == 0;
            }
            if (k::TYPE_PREDICATE..=k::IMPORT_TYPE).contains(&parent_kind) {
                return true;
            }
            match parent_kind {
                k::EXPRESSION_WITH_TYPE_ARGUMENTS => is_part_of_type_expression_with_type_arguments(tree, parent),
                k::TYPE_PARAMETER | k::JS_DOC_TEMPLATE_TAG => tree.child(parent, F::Constraint) == node,
                k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::PARAMETER | k::VARIABLE_DECLARATION => {
                    tree.child(parent, F::Type) == node
                }
                k::FUNCTION_DECLARATION
                | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION
                | k::CONSTRUCTOR
                | k::METHOD_DECLARATION
                | k::METHOD_SIGNATURE
                | k::GET_ACCESSOR
                | k::SET_ACCESSOR
                | k::CALL_SIGNATURE
                | k::CONSTRUCT_SIGNATURE
                | k::INDEX_SIGNATURE
                | k::TYPE_ASSERTION_EXPRESSION => tree.child(parent, F::Type) == node,
                k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::TAGGED_TEMPLATE_EXPRESSION => {
                    tree.elements(parent, F::TypeArguments).contains(&node)
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn is_jsx_tag_name(tree: &Tree, node: NodeId) -> bool {
    let parent = tree.node(node).parent;
    matches!(tree.kind(parent), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_CLOSING_ELEMENT)
        && tree.child(parent, F::TagName) == node
}

/// `isExpressionNode`
pub fn is_expression_node(tree: &Tree, mut node: NodeId) -> bool {
    match tree.kind(node) {
        k::SUPER_KEYWORD
        | k::NULL_KEYWORD
        | k::TRUE_KEYWORD
        | k::FALSE_KEYWORD
        | k::REGULAR_EXPRESSION_LITERAL
        | k::ARRAY_LITERAL_EXPRESSION
        | k::OBJECT_LITERAL_EXPRESSION
        | k::PROPERTY_ACCESS_EXPRESSION
        | k::ELEMENT_ACCESS_EXPRESSION
        | k::CALL_EXPRESSION
        | k::NEW_EXPRESSION
        | k::TAGGED_TEMPLATE_EXPRESSION
        | k::AS_EXPRESSION
        | k::TYPE_ASSERTION_EXPRESSION
        | k::SATISFIES_EXPRESSION
        | k::NON_NULL_EXPRESSION
        | k::PARENTHESIZED_EXPRESSION
        | k::FUNCTION_EXPRESSION
        | k::CLASS_EXPRESSION
        | k::ARROW_FUNCTION
        | k::VOID_EXPRESSION
        | k::DELETE_EXPRESSION
        | k::TYPE_OF_EXPRESSION
        | k::PREFIX_UNARY_EXPRESSION
        | k::POSTFIX_UNARY_EXPRESSION
        | k::BINARY_EXPRESSION
        | k::CONDITIONAL_EXPRESSION
        | k::SPREAD_ELEMENT
        | k::TEMPLATE_EXPRESSION
        | k::OMITTED_EXPRESSION
        | k::JSX_ELEMENT
        | k::JSX_SELF_CLOSING_ELEMENT
        | k::JSX_FRAGMENT
        | k::YIELD_EXPRESSION
        | k::AWAIT_EXPRESSION => true,
        k::META_PROPERTY => {
            let parent = tree.node(node).parent;
            !is_import_call(tree, parent) || tree.child(parent, F::Expression) != node
        }
        k::EXPRESSION_WITH_TYPE_ARGUMENTS => {
            let parent = tree.node(node).parent;
            !is_heritage_clause(tree, parent) && tree.kind(parent) != k::JS_DOC_AUGMENTS_TAG
        }
        kind @ (k::QUALIFIED_NAME | k::JS_DOC_MEMBER_NAME) => {
            if kind == k::QUALIFIED_NAME {
                while tree.kind(tree.node(node).parent) == k::QUALIFIED_NAME {
                    node = tree.node(node).parent;
                }
            } else {
                while tree.kind(tree.node(node).parent) == k::JS_DOC_MEMBER_NAME {
                    node = tree.node(node).parent;
                }
            }
            let parent = tree.kind(tree.node(node).parent);
            parent == k::TYPE_QUERY
                || is_js_doc_link_like(parent)
                || parent == k::JS_DOC_NAME_REFERENCE
                || parent == k::JS_DOC_MEMBER_NAME
                || is_jsx_tag_name(tree, node)
        }
        k::PRIVATE_IDENTIFIER => {
            let parent = tree.node(node).parent;
            is_binary(tree, parent) && tree.child(parent, F::Left) == node && binary_operator(tree, parent) == k::IN_KEYWORD
        }
        k::IDENTIFIER => {
            let parent = tree.kind(tree.node(node).parent);
            if parent == k::TYPE_QUERY
                || is_js_doc_link_like(parent)
                || parent == k::JS_DOC_NAME_REFERENCE
                || parent == k::JS_DOC_MEMBER_NAME
                || is_jsx_tag_name(tree, node)
            {
                return true;
            }
            is_in_expression_context(tree, node)
        }
        k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::THIS_KEYWORD => {
            is_in_expression_context(tree, node)
        }
        _ => false,
    }
}

/// `isInExpressionContext`
pub fn is_in_expression_context(tree: &Tree, node: NodeId) -> bool {
    let parent = tree.node(node).parent;
    let is = |field: F| tree.child(parent, field) == node;
    match tree.kind(parent) {
        k::VARIABLE_DECLARATION
        | k::PARAMETER
        | k::PROPERTY_DECLARATION
        | k::PROPERTY_SIGNATURE
        | k::ENUM_MEMBER
        | k::PROPERTY_ASSIGNMENT
        | k::BINDING_ELEMENT => is(F::Initializer),
        k::EXPRESSION_STATEMENT
        | k::IF_STATEMENT
        | k::DO_STATEMENT
        | k::WHILE_STATEMENT
        | k::RETURN_STATEMENT
        | k::WITH_STATEMENT
        | k::SWITCH_STATEMENT
        | k::CASE_CLAUSE
        | k::THROW_STATEMENT => is(F::Expression),
        k::FOR_STATEMENT => {
            let initializer = tree.child(parent, F::Initializer);
            (initializer == node && tree.kind(initializer) != k::VARIABLE_DECLARATION_LIST) || is(F::Condition) || is(F::Incrementor)
        }
        k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => {
            let initializer = tree.child(parent, F::Initializer);
            (initializer == node && tree.kind(initializer) != k::VARIABLE_DECLARATION_LIST) || is(F::Expression)
        }
        k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION | k::TEMPLATE_SPAN | k::COMPUTED_PROPERTY_NAME | k::SATISFIES_EXPRESSION => {
            is(F::Expression)
        }
        k::DECORATOR | k::JSX_EXPRESSION | k::JSX_SPREAD_ATTRIBUTE | k::SPREAD_ASSIGNMENT => true,
        k::EXPRESSION_WITH_TYPE_ARGUMENTS => is(F::Expression) && !is_part_of_type_node(tree, parent),
        k::SHORTHAND_PROPERTY_ASSIGNMENT => is(F::ObjectAssignmentInitializer),
        _ => is_expression_node(tree, parent),
    }
}

/// `isPartOfTypeQuery`
pub fn is_part_of_type_query(tree: &Tree, mut node: NodeId) -> bool {
    while matches!(tree.kind(node), k::QUALIFIED_NAME | k::IDENTIFIER) {
        node = tree.node(node).parent;
    }
    tree.kind(node) == k::TYPE_QUERY
}

/// `isIdentifierName`: the identifier names a property, where a keyword is allowed.
pub fn is_identifier_name(tree: &Tree, node: NodeId) -> bool {
    let parent = tree.node(node).parent;
    match tree.kind(parent) {
        k::PROPERTY_DECLARATION
        | k::PROPERTY_SIGNATURE
        | k::METHOD_DECLARATION
        | k::METHOD_SIGNATURE
        | k::GET_ACCESSOR
        | k::SET_ACCESSOR
        | k::ENUM_MEMBER
        | k::PROPERTY_ASSIGNMENT
        | k::PROPERTY_ACCESS_EXPRESSION => tree.child(parent, F::Name) == node,
        k::QUALIFIED_NAME => tree.child(parent, F::Right) == node,
        k::BINDING_ELEMENT | k::IMPORT_SPECIFIER => tree.child(parent, F::PropertyName) == node,
        k::EXPORT_SPECIFIER
        | k::JSX_ATTRIBUTE
        | k::JSX_SELF_CLOSING_ELEMENT
        | k::JSX_OPENING_ELEMENT
        | k::JSX_CLOSING_ELEMENT => true,
        _ => false,
    }
}

// ---- JSDoc ---------------------------------------------------------------------------------

pub fn can_have_js_doc(kind: u16) -> bool {
    matches!(
        kind,
        k::ARROW_FUNCTION
            | k::BINARY_EXPRESSION
            | k::BLOCK
            | k::BREAK_STATEMENT
            | k::CALL_SIGNATURE
            | k::CASE_CLAUSE
            | k::CLASS_DECLARATION
            | k::CLASS_EXPRESSION
            | k::CLASS_STATIC_BLOCK_DECLARATION
            | k::CONSTRUCTOR
            | k::CONSTRUCTOR_TYPE
            | k::CONSTRUCT_SIGNATURE
            | k::CONTINUE_STATEMENT
            | k::DEBUGGER_STATEMENT
            | k::DO_STATEMENT
            | k::ELEMENT_ACCESS_EXPRESSION
            | k::EMPTY_STATEMENT
            | k::END_OF_FILE_TOKEN
            | k::ENUM_DECLARATION
            | k::ENUM_MEMBER
            | k::EXPORT_ASSIGNMENT
            | k::EXPORT_DECLARATION
            | k::EXPORT_SPECIFIER
            | k::EXPRESSION_STATEMENT
            | k::FOR_IN_STATEMENT
            | k::FOR_OF_STATEMENT
            | k::FOR_STATEMENT
            | k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::FUNCTION_TYPE
            | k::GET_ACCESSOR
            | k::IDENTIFIER
            | k::IF_STATEMENT
            | k::IMPORT_DECLARATION
            | k::IMPORT_EQUALS_DECLARATION
            | k::INDEX_SIGNATURE
            | k::INTERFACE_DECLARATION
            | k::JS_DOC_FUNCTION_TYPE
            | k::JS_DOC_SIGNATURE
            | k::LABELED_STATEMENT
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::MODULE_DECLARATION
            | k::NAMED_TUPLE_MEMBER
            | k::NAMESPACE_EXPORT_DECLARATION
            | k::OBJECT_LITERAL_EXPRESSION
            | k::PARAMETER
            | k::PARENTHESIZED_EXPRESSION
            | k::PROPERTY_ACCESS_EXPRESSION
            | k::PROPERTY_ASSIGNMENT
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::RETURN_STATEMENT
            | k::SEMICOLON_CLASS_ELEMENT
            | k::SET_ACCESSOR
            | k::SHORTHAND_PROPERTY_ASSIGNMENT
            | k::SPREAD_ASSIGNMENT
            | k::SWITCH_STATEMENT
            | k::THROW_STATEMENT
            | k::TRY_STATEMENT
            | k::TYPE_ALIAS_DECLARATION
            | k::TYPE_PARAMETER
            | k::VARIABLE_DECLARATION
            | k::VARIABLE_STATEMENT
            | k::WHILE_STATEMENT
            | k::WITH_STATEMENT
    )
}

/// The JSDoc comments of a node that can have them.
pub fn js_doc_nodes(tree: &Tree, node: NodeId) -> &[NodeId] {
    if can_have_js_doc(tree.kind(node)) {
        tree.js_doc(node)
    } else {
        &[]
    }
}

fn nested_module_declaration(tree: &Tree, node: NodeId) -> NodeId {
    if tree.kind(node) != k::MODULE_DECLARATION {
        return 0;
    }
    let body = tree.child(node, F::Body);
    if body != 0 && tree.kind(body) == k::MODULE_DECLARATION {
        body
    } else {
        0
    }
}

fn single_variable_of_variable_statement(tree: &Tree, node: NodeId) -> NodeId {
    if tree.kind(node) != k::VARIABLE_STATEMENT {
        return 0;
    }
    tree.elements(tree.child(node, F::DeclarationList), F::Declarations).first().copied().unwrap_or(0)
}

fn single_initializer_of_statement_or_property(tree: &Tree, node: NodeId) -> NodeId {
    match tree.kind(node) {
        k::VARIABLE_STATEMENT => match single_variable_of_variable_statement(tree, node) {
            0 => 0,
            v => tree.child(v, F::Initializer),
        },
        k::PROPERTY_DECLARATION | k::PROPERTY_ASSIGNMENT => tree.child(node, F::Initializer),
        _ => 0,
    }
}

fn source_of_defaulted_assignment(tree: &Tree, node: NodeId) -> NodeId {
    if tree.kind(node) != k::EXPRESSION_STATEMENT {
        return 0;
    }
    let e = tree.child(node, F::Expression);
    if !is_binary(tree, e) || assignment_declaration_kind(tree, e) == 0 {
        return 0;
    }
    let right = tree.child(e, F::Right);
    if is_binary(tree, right) && matches!(binary_operator(tree, right), k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN) {
        tree.child(right, F::Right)
    } else {
        0
    }
}

fn source_of_assignment(tree: &Tree, node: NodeId) -> NodeId {
    if tree.kind(node) != k::EXPRESSION_STATEMENT {
        return 0;
    }
    let e = tree.child(node, F::Expression);
    if is_binary(tree, e) && binary_operator(tree, e) == k::EQUALS_TOKEN {
        right_most_assigned_expression(tree, e)
    } else {
        0
    }
}

fn next_js_doc_comment_location(tree: &Tree, node: NodeId) -> NodeId {
    let parent = tree.node(node).parent;
    let kind = tree.kind(parent);
    if kind == k::PROPERTY_ASSIGNMENT
        || kind == k::EXPORT_ASSIGNMENT
        || kind == k::PROPERTY_DECLARATION
        || (kind == k::EXPRESSION_STATEMENT && tree.kind(node) == k::PROPERTY_ACCESS_EXPRESSION)
        || kind == k::RETURN_STATEMENT
        || nested_module_declaration(tree, parent) != 0
        || is_assignment_expression(tree, node, false)
    {
        return parent;
    }
    let grandparent = tree.node(parent).parent;
    if grandparent == 0 {
        return 0;
    }
    if single_variable_of_variable_statement(tree, grandparent) == node || is_assignment_expression(tree, parent, false) {
        return grandparent;
    }
    let great = tree.node(grandparent).parent;
    if great != 0
        && (single_variable_of_variable_statement(tree, great) != 0
            || single_initializer_of_statement_or_property(tree, great) == node
            || source_of_defaulted_assignment(tree, great) != 0)
    {
        return great;
    }
    0
}

fn owns_js_doc_tag(tree: &Tree, host: NodeId, tag: NodeId) -> bool {
    if !matches!(tree.kind(tag), k::JS_DOC_TYPE_TAG | k::JS_DOC_SATISFIES_TAG) {
        return true;
    }
    let parent = tree.node(tag).parent;
    if parent == 0 || tree.kind(parent) != k::JS_DOC {
        return true;
    }
    let owner = tree.node(parent).parent;
    tree.kind(owner) != k::PARENTHESIZED_EXPRESSION || owner == host
}

/// `filterOwnedJSDocTags` followed by the flattening of `getJSDocTagsWorker`.
fn owned_tags(tree: &Tree, host: NodeId, comments: &[NodeId], out: &mut Vec<NodeId>) {
    let Some(&last) = comments.last() else { return };
    for &doc in comments {
        for &tag in tree.elements(doc, F::Tags) {
            let keep = if doc == last { owns_js_doc_tag(tree, host, tag) } else { tree.kind(tag) == k::JS_DOC_OVERLOAD_TAG };
            if keep {
                out.push(tag);
            }
        }
    }
}

/// `getJSDocTags`: the tags that document a node, wherever its comments are written.
pub fn js_doc_tags(tree: &Tree, host: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    if !can_have_js_doc(tree.kind(host)) {
        return out;
    }
    let is_variable_like = matches!(
        tree.kind(host),
        k::BINDING_ELEMENT
            | k::ENUM_MEMBER
            | k::PARAMETER
            | k::PROPERTY_ASSIGNMENT
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::SHORTHAND_PROPERTY_ASSIGNMENT
            | k::VARIABLE_DECLARATION
    );
    if is_variable_like {
        let initializer = tree.child(host, F::Initializer);
        if initializer != 0 && !js_doc_nodes(tree, initializer).is_empty() {
            owned_tags(tree, host, js_doc_nodes(tree, initializer), &mut out);
        }
    }
    let mut node = host;
    while node != 0 && tree.node(node).parent != 0 {
        if !js_doc_nodes(tree, node).is_empty() {
            owned_tags(tree, host, js_doc_nodes(tree, node), &mut out);
        }
        match tree.kind(node) {
            k::PARAMETER => {
                out.extend(js_doc_parameter_tags(tree, node));
                break;
            }
            k::TYPE_PARAMETER => {
                out.extend(js_doc_type_parameter_tags(tree, node));
                break;
            }
            _ => node = next_js_doc_comment_location(tree, node),
        }
    }
    out
}

fn js_doc_parameter_tags(tree: &Tree, param: NodeId) -> Vec<NodeId> {
    let name = tree.child(param, F::Name);
    if name == 0 {
        return Vec::new();
    }
    let parent = tree.node(param).parent;
    let tags = js_doc_tags(tree, parent).into_iter().filter(|&t| tree.kind(t) == k::JS_DOC_PARAMETER_TAG);
    if is_identifier(tree, name) {
        tags.filter(|&t| {
            let tag_name = tree.child(t, F::Name);
            is_identifier(tree, tag_name) && tree.text(tag_name) == tree.text(name)
        })
        .collect()
    } else {
        let index = tree.elements(parent, F::Parameters).iter().position(|&p| p == param).unwrap_or(0);
        tags.skip(index).take(1).collect()
    }
}

fn js_doc_type_parameter_tags(tree: &Tree, param: NodeId) -> Vec<NodeId> {
    let name = tree.text(tree.child(param, F::Name));
    js_doc_tags(tree, tree.node(param).parent)
        .into_iter()
        .filter(|&t| {
            tree.kind(t) == k::JS_DOC_TEMPLATE_TAG
                && tree.elements(t, F::TypeParameters).iter().any(|&p| tree.text(tree.child(p, F::Name)) == name)
        })
        .collect()
}

/// `getJSDocTypeTag`: the `@type` tag with a type, or 0.
pub fn js_doc_type_tag(tree: &Tree, node: NodeId) -> NodeId {
    let tag = js_doc_tags(tree, node).into_iter().find(|&t| tree.kind(t) == k::JS_DOC_TYPE_TAG).unwrap_or(0);
    if tag == 0 {
        return 0;
    }
    let expression = tree.child(tag, F::TypeExpression);
    if expression != 0 && tree.child(expression, F::Type) != 0 {
        tag
    } else {
        0
    }
}

/// `getJSDocHost`
pub fn js_doc_host(tree: &Tree, node: NodeId) -> NodeId {
    let doc = find_ancestor(tree, tree.node(node).parent, |n| tree.kind(n) == k::JS_DOC);
    if doc == 0 {
        return 0;
    }
    let host = tree.node(doc).parent;
    if host != 0 && tree.js_doc(host).last() == Some(&doc) {
        host
    } else {
        0
    }
}

fn effective_js_doc_host(tree: &Tree, node: NodeId) -> NodeId {
    let host = js_doc_host(tree, node);
    if host == 0 {
        return 0;
    }
    [
        source_of_defaulted_assignment(tree, host),
        source_of_assignment(tree, host),
        single_initializer_of_statement_or_property(tree, host),
        single_variable_of_variable_statement(tree, host),
        nested_module_declaration(tree, host),
    ]
    .into_iter()
    .find(|&n| n != 0)
    .unwrap_or(host)
}

/// `getHostSignatureFromJSDoc`
pub fn host_signature_from_js_doc(tree: &Tree, node: NodeId) -> NodeId {
    let host = effective_js_doc_host(tree, node);
    if host == 0 {
        return 0;
    }
    if tree.kind(host) == k::PROPERTY_SIGNATURE {
        let ty = tree.child(host, F::Type);
        if ty != 0 && is_function_like(tree, ty) {
            return ty;
        }
    }
    if is_function_like(tree, host) {
        host
    } else {
        0
    }
}

/// `getEffectiveContainerForJSDocTemplateTag`
pub fn effective_container_for_js_doc_template_tag(tree: &Tree, node: NodeId) -> NodeId {
    let parent = tree.node(node).parent;
    if tree.kind(parent) == k::JS_DOC {
        if let Some(&alias) = tree.elements(parent, F::Tags).iter().find(|&&t| is_js_doc_type_alias(tree, t)) {
            return alias;
        }
    }
    host_signature_from_js_doc(tree, node)
}

// ---- assignment declarations of JavaScript files -------------------------------------------

/// `AssignmentDeclarationKind`
pub mod assignment {
    pub const NONE: u8 = 0;
    pub const EXPORTS_PROPERTY: u8 = 1;
    pub const MODULE_EXPORTS: u8 = 2;
    pub const PROTOTYPE_PROPERTY: u8 = 3;
    pub const THIS_PROPERTY: u8 = 4;
    pub const PROPERTY: u8 = 5;
    pub const PROTOTYPE: u8 = 6;
    pub const OBJECT_DEFINE_PROPERTY_VALUE: u8 = 7;
    pub const OBJECT_DEFINE_PROPERTY_EXPORTS: u8 = 8;
    pub const OBJECT_DEFINE_PROTOTYPE_PROPERTY: u8 = 9;
}

pub fn assignment_declaration_kind(tree: &Tree, expr: NodeId) -> u8 {
    let special = assignment_declaration_kind_worker(tree, expr);
    if special == assignment::PROPERTY || is_in_js_file(tree, expr) {
        special
    } else {
        assignment::NONE
    }
}

fn assignment_declaration_kind_worker(tree: &Tree, expr: NodeId) -> u8 {
    use assignment::*;
    if tree.kind(expr) == k::CALL_EXPRESSION {
        if !is_bindable_object_define_property_call(tree, expr) {
            return NONE;
        }
        let entity = tree.elements(expr, F::Arguments)[0];
        if is_exports_identifier(tree, entity) || is_module_exports_access_expression(tree, entity) {
            return OBJECT_DEFINE_PROPERTY_EXPORTS;
        }
        if is_bindable_static_access_expression(tree, entity, false) && element_or_property_access_name_is(tree, entity, "prototype") {
            return OBJECT_DEFINE_PROTOTYPE_PROPERTY;
        }
        return OBJECT_DEFINE_PROPERTY_VALUE;
    }
    let left = tree.child(expr, F::Left);
    if binary_operator(tree, expr) != k::EQUALS_TOKEN
        || !is_access_expression(tree, left)
        || is_void_zero(tree, right_most_assigned_expression(tree, expr))
    {
        return NONE;
    }
    if is_bindable_static_name_expression(tree, tree.child(left, F::Expression), true)
        && element_or_property_access_name_is(tree, left, "prototype")
    {
        // `getInitializerOfBinaryExpression`: the right end of a chain of any binary operators.
        let mut initializer = tree.child(expr, F::Right);
        while is_binary(tree, initializer) {
            initializer = tree.child(initializer, F::Right);
        }
        if tree.kind(initializer) == k::OBJECT_LITERAL_EXPRESSION {
            return PROTOTYPE;
        }
    }
    assignment_declaration_property_access_kind(tree, left)
}

pub fn assignment_declaration_property_access_kind(tree: &Tree, lhs: NodeId) -> u8 {
    use assignment::*;
    let expression = tree.child(lhs, F::Expression);
    if tree.kind(expression) == k::THIS_KEYWORD {
        return THIS_PROPERTY;
    } else if is_module_exports_access_expression(tree, lhs) {
        return MODULE_EXPORTS;
    } else if is_bindable_static_name_expression(tree, expression, true) {
        if is_prototype_access(tree, expression) {
            return PROTOTYPE_PROPERTY;
        }
        let mut next_to_last = lhs;
        while !is_identifier(tree, tree.child(next_to_last, F::Expression)) {
            next_to_last = tree.child(next_to_last, F::Expression);
        }
        let id = tree.child(next_to_last, F::Expression);
        if (text_is(tree.text(id), "exports")
            || (text_is(tree.text(id), "module") && element_or_property_access_name_is(tree, next_to_last, "exports")))
            && is_bindable_static_access_expression(tree, lhs, false)
        {
            return EXPORTS_PROPERTY;
        }
        if is_bindable_static_name_expression(tree, lhs, true)
            || (tree.kind(lhs) == k::ELEMENT_ACCESS_EXPRESSION && is_dynamic_name(tree, lhs))
        {
            return PROPERTY;
        }
    }
    NONE
}

fn is_void_zero(tree: &Tree, node: NodeId) -> bool {
    if tree.kind(node) != k::VOID_EXPRESSION {
        return false;
    }
    let e = tree.child(node, F::Expression);
    tree.kind(e) == k::NUMERIC_LITERAL && text_is(tree.text(e), "0")
}

pub fn is_bindable_object_define_property_call(tree: &Tree, expr: NodeId) -> bool {
    let arguments = tree.elements(expr, F::Arguments);
    if arguments.len() != 3 {
        return false;
    }
    let callee = tree.child(expr, F::Expression);
    if tree.kind(callee) != k::PROPERTY_ACCESS_EXPRESSION {
        return false;
    }
    let object = tree.child(callee, F::Expression);
    is_identifier(tree, object)
        && text_is(tree.text(object), "Object")
        && text_is(tree.text(tree.child(callee, F::Name)), "defineProperty")
        && is_string_or_numeric_literal_like(tree, arguments[1])
        && is_bindable_static_name_expression(tree, arguments[0], true)
}

pub fn is_literal_like_element_access(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::ELEMENT_ACCESS_EXPRESSION && is_string_or_numeric_literal_like(tree, tree.child(node, F::ArgumentExpression))
}

pub fn is_bindable_static_access_expression(tree: &Tree, node: NodeId, exclude_this: bool) -> bool {
    if tree.kind(node) == k::PROPERTY_ACCESS_EXPRESSION {
        let expression = tree.child(node, F::Expression);
        if (!exclude_this && tree.kind(expression) == k::THIS_KEYWORD)
            || (is_identifier(tree, tree.child(node, F::Name)) && is_bindable_static_name_expression(tree, expression, true))
        {
            return true;
        }
    }
    is_bindable_static_element_access_expression(tree, node, exclude_this)
}

pub fn is_bindable_static_element_access_expression(tree: &Tree, node: NodeId, exclude_this: bool) -> bool {
    if !is_literal_like_element_access(tree, node) {
        return false;
    }
    let expression = tree.child(node, F::Expression);
    (!exclude_this && tree.kind(expression) == k::THIS_KEYWORD)
        || is_entity_name_expression(tree, expression)
        || is_bindable_static_access_expression(tree, expression, true)
}

pub fn is_bindable_static_name_expression(tree: &Tree, node: NodeId, exclude_this: bool) -> bool {
    is_entity_name_expression(tree, node) || is_bindable_static_access_expression(tree, node, exclude_this)
}

pub fn is_prototype_access(tree: &Tree, node: NodeId) -> bool {
    is_bindable_static_access_expression(tree, node, false) && element_or_property_access_name_is(tree, node, "prototype")
}

pub fn is_exports_identifier(tree: &Tree, node: NodeId) -> bool {
    is_identifier(tree, node) && text_is(tree.text(node), "exports")
}

pub fn is_module_exports_access_expression(tree: &Tree, node: NodeId) -> bool {
    (tree.kind(node) == k::PROPERTY_ACCESS_EXPRESSION || is_literal_like_element_access(tree, node)) && {
        let expression = tree.child(node, F::Expression);
        is_identifier(tree, expression) && text_is(tree.text(expression), "module")
    } && element_or_property_access_name_is(tree, node, "exports")
}

/// `getElementOrPropertyAccessArgumentExpressionOrName`
pub fn access_argument_or_name(tree: &Tree, node: NodeId) -> NodeId {
    if tree.kind(node) == k::PROPERTY_ACCESS_EXPRESSION {
        return tree.child(node, F::Name);
    }
    let argument = skip_parentheses(tree, tree.child(node, F::ArgumentExpression));
    if is_string_or_numeric_literal_like(tree, argument) {
        argument
    } else {
        node
    }
}

/// `getElementOrPropertyAccessName`
pub fn element_or_property_access_name(tree: &Tree, node: NodeId) -> Option<Vec<u16>> {
    let name = access_argument_or_name(tree, node);
    if name == 0 {
        None
    } else if is_identifier(tree, name) {
        Some(tree.text(name).to_vec())
    } else if is_string_or_numeric_literal_like(tree, name) {
        Some(escape_leading_underscores(tree.text(name)))
    } else {
        None
    }
}

fn element_or_property_access_name_is(tree: &Tree, node: NodeId, s: &str) -> bool {
    element_or_property_access_name(tree, node).is_some_and(|name| text_is(&name, s))
}

pub fn is_dynamic_name(tree: &Tree, name: NodeId) -> bool {
    let expr = match tree.kind(name) {
        k::COMPUTED_PROPERTY_NAME => tree.child(name, F::Expression),
        k::ELEMENT_ACCESS_EXPRESSION => skip_parentheses(tree, tree.child(name, F::ArgumentExpression)),
        _ => return false,
    };
    !is_string_or_numeric_literal_like(tree, expr) && !is_signed_numeric_literal(tree, expr)
}

/// `getNonAssignedNameOfDeclaration`
pub fn non_assigned_name_of_declaration(tree: &Tree, declaration: NodeId) -> NodeId {
    match tree.kind(declaration) {
        k::IDENTIFIER => return declaration,
        k::JS_DOC_PROPERTY_TAG | k::JS_DOC_PARAMETER_TAG => {
            let name = tree.child(declaration, F::Name);
            if tree.kind(name) == k::QUALIFIED_NAME {
                return tree.child(name, F::Right);
            }
        }
        k::CALL_EXPRESSION | k::BINARY_EXPRESSION => {
            use assignment::*;
            return match assignment_declaration_kind(tree, declaration) {
                EXPORTS_PROPERTY | THIS_PROPERTY | PROPERTY | PROTOTYPE_PROPERTY => {
                    access_argument_or_name(tree, tree.child(declaration, F::Left))
                }
                OBJECT_DEFINE_PROPERTY_VALUE | OBJECT_DEFINE_PROPERTY_EXPORTS | OBJECT_DEFINE_PROTOTYPE_PROPERTY => {
                    tree.elements(declaration, F::Arguments)[1]
                }
                _ => 0,
            };
        }
        k::JS_DOC_TYPEDEF_TAG => {
            return match declaration_name_property(tree, declaration) {
                0 => name_for_nameless_js_doc_typedef(tree, declaration),
                name => name,
            };
        }
        k::JS_DOC_ENUM_TAG => return name_for_nameless_js_doc_typedef(tree, declaration),
        k::EXPORT_ASSIGNMENT => {
            let expression = tree.child(declaration, F::Expression);
            return if is_identifier(tree, expression) { expression } else { 0 };
        }
        k::ELEMENT_ACCESS_EXPRESSION => {
            if is_bindable_static_element_access_expression(tree, declaration, false) {
                return tree.child(declaration, F::ArgumentExpression);
            }
        }
        // `declaration.name` of a property access, a qualified name has none.
        _ => {}
    }
    declaration_name_property(tree, declaration)
}

/// The `name` property of a node. A JSDoc type alias calls it `name` in TypeScript but keeps it
/// in `fullName` here.
pub fn declaration_name_property(tree: &Tree, node: NodeId) -> NodeId {
    match tree.kind(node) {
        k::JS_DOC_CALLBACK_TAG | k::JS_DOC_TYPEDEF_TAG => {
            let mut full = tree.child(node, F::FullName);
            while full != 0 && tree.kind(full) == k::MODULE_DECLARATION {
                let body = tree.child(full, F::Body);
                if body == 0 {
                    return tree.child(full, F::Name);
                }
                full = body;
            }
            full
        }
        _ => tree.child(node, F::Name),
    }
}

/// `nameForNamelessJSDocTypedef`
fn name_for_nameless_js_doc_typedef(tree: &Tree, declaration: NodeId) -> NodeId {
    let host = tree.node(tree.node(declaration).parent).parent;
    if host == 0 {
        return 0;
    }
    if is_declaration(tree, host) {
        return declaration_identifier(tree, host);
    }
    match tree.kind(host) {
        k::VARIABLE_STATEMENT => match single_variable_of_variable_statement(tree, host) {
            0 => 0,
            v => declaration_identifier(tree, v),
        },
        k::EXPRESSION_STATEMENT => {
            let mut expr = tree.child(host, F::Expression);
            if is_binary(tree, expr) && binary_operator(tree, expr) == k::EQUALS_TOKEN {
                expr = tree.child(expr, F::Left);
            }
            match tree.kind(expr) {
                k::PROPERTY_ACCESS_EXPRESSION => tree.child(expr, F::Name),
                k::ELEMENT_ACCESS_EXPRESSION => {
                    let argument = tree.child(expr, F::ArgumentExpression);
                    if is_identifier(tree, argument) {
                        argument
                    } else {
                        0
                    }
                }
                _ => 0,
            }
        }
        k::PARENTHESIZED_EXPRESSION => declaration_identifier(tree, tree.child(host, F::Expression)),
        k::LABELED_STATEMENT => {
            let statement = tree.child(host, F::Statement);
            if is_declaration(tree, statement) || is_expression(tree, statement) {
                declaration_identifier(tree, statement)
            } else {
                0
            }
        }
        _ => 0,
    }
}

fn declaration_identifier(tree: &Tree, node: NodeId) -> NodeId {
    let name = name_of_declaration(tree, node);
    if name != 0 && is_identifier(tree, name) {
        name
    } else {
        0
    }
}

fn assigned_name(tree: &Tree, node: NodeId) -> NodeId {
    let parent = tree.node(node).parent;
    if parent == 0 {
        return 0;
    }
    match tree.kind(parent) {
        k::PROPERTY_ASSIGNMENT | k::BINDING_ELEMENT => return tree.child(parent, F::Name),
        k::BINARY_EXPRESSION if tree.child(parent, F::Right) == node => {
            let left = tree.child(parent, F::Left);
            if is_identifier(tree, left) {
                return left;
            } else if is_access_expression(tree, left) {
                return access_argument_or_name(tree, left);
            }
        }
        k::VARIABLE_DECLARATION => {
            let name = tree.child(parent, F::Name);
            if is_identifier(tree, name) {
                return name;
            }
        }
        _ => {}
    }
    0
}

/// `getNameOfDeclaration`, or 0.
pub fn name_of_declaration(tree: &Tree, declaration: NodeId) -> NodeId {
    if declaration == 0 {
        return 0;
    }
    match non_assigned_name_of_declaration(tree, declaration) {
        0 if matches!(tree.kind(declaration), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::CLASS_EXPRESSION) => {
            assigned_name(tree, declaration)
        }
        name => name,
    }
}

pub fn has_dynamic_name(tree: &Tree, declaration: NodeId) -> bool {
    let name = name_of_declaration(tree, declaration);
    name != 0 && is_dynamic_name(tree, name)
}

// ---- positions -----------------------------------------------------------------------------

pub fn node_is_missing(tree: &Tree, node: NodeId) -> bool {
    if node == 0 {
        return true;
    }
    let n = tree.node(node);
    n.pos == n.end && n.kind != k::END_OF_FILE_TOKEN
}

/// `getTextOfNode`: the source of a node without its leading trivia.
pub fn source_text_of_node<'a>(tree: &Tree, text: &'a [u16], node: NodeId) -> &'a [u16] {
    if node_is_missing(tree, node) {
        return &[];
    }
    let n = tree.node(node);
    &text[chars::skip_trivia(text, n.pos as usize)..n.end as usize]
}

/// The first token at or after `pos`, as (start, end).
pub fn span_of_token_at(tree: &Tree, text: &[u16], pos: usize) -> (usize, usize) {
    let mut scanner = Scanner::new(text, tree.language_version, is_jsx_variant(tree.script_kind));
    scanner.reset_token_state(pos);
    scanner.scan();
    (scanner.token_start, scanner.pos)
}

/// `getTokenPosOfNode`
pub fn token_pos_of_node(tree: &Tree, text: &[u16], node: NodeId) -> usize {
    let n = tree.node(node);
    if node_is_missing(tree, node) {
        return n.pos as usize;
    }
    if is_js_doc_node_kind(n.kind) || n.kind == k::JSX_TEXT {
        return chars::skip_trivia_ex(text, n.pos as usize, false, true, false);
    }
    chars::skip_trivia_ex(text, n.pos as usize, false, false, n.flags & flags::JSDOC != 0)
}

fn line_end(text: &[u16], pos: usize) -> Option<usize> {
    let mut i = pos;
    while i < text.len() {
        if chars::is_line_break(i32::from(text[i])) {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn error_span_for_arrow_function(tree: &Tree, text: &[u16], node: NodeId) -> (usize, usize) {
    let n = tree.node(node);
    let pos = chars::skip_trivia(text, n.pos as usize);
    let body = tree.child(node, F::Body);
    if body != 0 && tree.kind(body) == k::BLOCK {
        let b = tree.node(body);
        // The body spans lines: the span ends with the last character of the body's first line.
        if let Some(end) = line_end(text, b.pos as usize) {
            if end < b.end as usize {
                return (pos, end - pos);
            }
        }
    }
    (pos, n.end as usize - pos)
}

/// `getErrorSpanForNode`, as (start, length).
pub fn error_span_for_node(tree: &Tree, text: &[u16], node: NodeId) -> (usize, usize) {
    let n = tree.node(node);
    let token_span = |pos: usize| {
        let (start, end) = span_of_token_at(tree, text, pos);
        (start, end - start)
    };
    let mut error_node = node;
    match n.kind {
        k::SOURCE_FILE => {
            let pos = chars::skip_trivia(text, 0);
            return if pos == text.len() { (0, 0) } else { token_span(pos) };
        }
        k::VARIABLE_DECLARATION
        | k::BINDING_ELEMENT
        | k::CLASS_DECLARATION
        | k::CLASS_EXPRESSION
        | k::INTERFACE_DECLARATION
        | k::MODULE_DECLARATION
        | k::ENUM_DECLARATION
        | k::ENUM_MEMBER
        | k::FUNCTION_DECLARATION
        | k::FUNCTION_EXPRESSION
        | k::METHOD_DECLARATION
        | k::GET_ACCESSOR
        | k::SET_ACCESSOR
        | k::TYPE_ALIAS_DECLARATION
        | k::PROPERTY_DECLARATION
        | k::PROPERTY_SIGNATURE
        | k::NAMESPACE_IMPORT => error_node = tree.child(node, F::Name),
        k::ARROW_FUNCTION => return error_span_for_arrow_function(tree, text, node),
        k::CASE_CLAUSE | k::DEFAULT_CLAUSE => {
            let start = chars::skip_trivia(text, n.pos as usize);
            let end = tree.elements(node, F::Statements).first().map_or(n.end, |&s| tree.node(s).pos) as usize;
            return (start, end - start);
        }
        k::RETURN_STATEMENT | k::YIELD_EXPRESSION => return token_span(chars::skip_trivia(text, n.pos as usize)),
        k::SATISFIES_EXPRESSION => {
            let expression = tree.node(tree.child(node, F::Expression));
            return token_span(chars::skip_trivia(text, expression.end as usize));
        }
        k::JS_DOC_SATISFIES_TAG => {
            let tag_name = tree.node(tree.child(node, F::TagName));
            return token_span(chars::skip_trivia(text, tag_name.pos as usize));
        }
        k::CONSTRUCTOR => {
            let start = chars::skip_trivia(text, n.pos as usize);
            let mut scanner = Scanner::new(text, tree.language_version, is_jsx_variant(tree.script_kind));
            scanner.reset_token_state(start);
            let mut token = scanner.scan();
            while token != k::CONSTRUCTOR_KEYWORD && token != k::END_OF_FILE_TOKEN {
                token = scanner.scan();
            }
            return (start, scanner.pos - start);
        }
        _ => {}
    }
    if error_node == 0 {
        return token_span(n.pos as usize);
    }
    let e = tree.node(error_node);
    let pos = if node_is_missing(tree, error_node) || n.kind == k::JSX_TEXT {
        e.pos as usize
    } else {
        chars::skip_trivia(text, e.pos as usize)
    };
    (pos, (e.end as usize).saturating_sub(pos))
}
