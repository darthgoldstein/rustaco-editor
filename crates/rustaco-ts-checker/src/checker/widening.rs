//! Widening: literal `null`, `undefined` and object literal types become what a mutable place
//! holds, and the implicit `any`s that leaves are reported.

use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::Checker;
use crate::generated::flags::{object_flags as of, type_flags as tf, union_reduction};

impl<'p> Checker<'p> {
    pub(crate) fn get_widened_type(&mut self, t: TypeId) -> TypeId {
        self.get_widened_type_with_context(t, None)
    }

    pub(crate) fn get_widened_type_with_context(&mut self, t: TypeId, context: Option<u32>) -> TypeId {
        if self.object_flags(t) & of::REQUIRES_WIDENING == 0 {
            return t;
        }
        if context.is_none() && self.ty(t).widened != 0 {
            return self.ty(t).widened;
        }
        let flags = self.flags(t);
        let mut result = 0;
        if flags & (tf::ANY | tf::NULLABLE) != 0 {
            result = self.intrinsics.any;
        } else if self.is_object_literal_type(t) {
            result = self.get_widened_type_of_object_literal(t, context);
        } else if flags & tf::UNION != 0 {
            let types = self.types_of(t);
            let union_context = match context {
                Some(c) => c,
                None => self.create_widening_context(types.clone()),
            };
            let widened: Vec<TypeId> = types
                .iter()
                .map(|&c| {
                    if self.flags(c) & tf::NULLABLE != 0 {
                        c
                    } else {
                        self.get_widened_type_with_context(c, Some(union_context))
                    }
                })
                .collect();
            let mut any_empty = false;
            for &c in &widened {
                any_empty = any_empty || self.is_empty_object_type(c);
            }
            let reduction = if any_empty { union_reduction::SUBTYPE } else { union_reduction::LITERAL };
            result = self.get_union_type_ex(&widened, reduction, 0, None, 0);
        } else if flags & tf::INTERSECTION != 0 {
            let widened: Vec<TypeId> = self.types_of(t).into_iter().map(|c| self.get_widened_type(c)).collect();
            result = self.get_intersection_type(&widened);
        } else if self.is_array_or_tuple_type(t) {
            let target = self.object(t).target;
            let arguments: Vec<TypeId> = self.get_type_arguments(t).iter().map(|&a| self.get_widened_type(a)).collect();
            result = self.create_type_reference(target, Some(arguments.into()));
        }
        if result != 0 && context.is_none() {
            self.ty_mut(t).widened = result;
        }
        if result != 0 {
            result
        } else {
            t
        }
    }

    pub(crate) fn is_object_literal_type(&self, t: TypeId) -> bool {
        self.object_flags(t) & of::OBJECT_LITERAL != 0
    }

    pub(crate) fn is_array_type(&self, t: TypeId) -> bool {
        self.object_flags(t) & of::REFERENCE != 0 && {
            let target = self.object(t).target;
            target == self.global_array_type || target == self.global_readonly_array_type
        }
    }

    pub(crate) fn is_tuple_type(&self, t: TypeId) -> bool {
        self.object_flags(t) & of::REFERENCE != 0 && self.object_flags(self.object(t).target) & of::TUPLE != 0
    }

    pub(crate) fn is_array_or_tuple_type(&self, t: TypeId) -> bool {
        self.is_array_type(t) || self.is_tuple_type(t)
    }

    fn report_widening_errors_in_type(&mut self, t: TypeId) -> bool {
        let mut reported = false;
        if self.object_flags(t) & of::CONTAINS_WIDENING_TYPE != 0 {
            if self.flags(t) & tf::UNION != 0 {
                let types = self.types_of(t);
                let mut any_empty = false;
                for &c in &types {
                    any_empty = any_empty || self.is_empty_object_type(c);
                }
                if any_empty {
                    reported = true;
                } else {
                    for c in types {
                        if !reported {
                            reported = self.report_widening_errors_in_type(c);
                        }
                    }
                }
            } else if self.is_array_or_tuple_type(t) {
                for &c in self.get_type_arguments(t).iter() {
                    if !reported {
                        reported = self.report_widening_errors_in_type(c);
                    }
                }
            } else if self.is_object_literal_type(t) {
                for p in self.get_properties_of_object_type(t).iter().copied() {
                    let property_type = self.get_type_of_symbol(p);
                    if self.object_flags(property_type) & of::CONTAINS_WIDENING_TYPE != 0 {
                        reported = self.report_widening_errors_in_type(property_type);
                        if !reported {
                            let type_symbol = self.ty(t).symbol;
                            let type_declaration = self.symbol(type_symbol).value_declaration;
                            let declarations = self.symbol(p).declarations.clone();
                            let found = declarations.into_iter().find(|&declaration| {
                                let symbol = self.node_symbol(declaration);
                                let value = self.symbol(symbol).value_declaration;
                                value.is_some() && self.parent(value) == type_declaration
                            });
                            if let Some(declaration) = found {
                                let name = self.symbol_to_string(p);
                                let widened = self.get_widened_type(property_type);
                                let text = self.type_to_string(widened);
                                self.error(declaration, d::Object_literal_s_property_0_implicitly_has_an_1_type, &[&name, &text]);
                                reported = true;
                            }
                        }
                    }
                }
            }
        }
        reported
    }

    pub(crate) fn error_or_suggestion(&mut self, is_error: bool, location: Node, message: Message, args: &[&[u16]]) {
        // Suggestions are not among the semantic diagnostics.
        if is_error {
            self.error(location, message, args);
        }
    }

    pub(crate) fn report_implicit_any(&mut self, declaration: Node, t: TypeId, widening_kind: Option<u32>) {
        let widened = self.get_widened_type(t);
        let type_text = self.type_to_string(widened);
        if self.is_in_js_file(declaration) && !self.is_check_js_enabled_for_file(declaration.file) {
            return;
        }
        let strict = self.program.options.no_implicit_any();
        let kind = self.kind(declaration);
        let message = match kind {
            k::BINARY_EXPRESSION | k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => {
                if strict {
                    d::Member_0_implicitly_has_an_1_type
                } else {
                    d::Member_0_implicitly_has_an_1_type_but_a_better_type_may_be_inferred_from_usage
                }
            }
            k::PARAMETER => {
                let name = self.name(declaration);
                let dots = self.child(declaration, F::DotDotDotToken).is_some();
                if self.kind(name) == k::IDENTIFIER {
                    let parent = self.parent(declaration);
                    let parameters = self.parameters_of(parent);
                    if matches!(self.kind(parent), k::CALL_SIGNATURE | k::METHOD_SIGNATURE | k::FUNCTION_TYPE) {
                        if let Some(index) = parameters.iter().position(|&p| p == declaration) {
                            let text = self.text(name);
                            let resolved = self.resolve_name(declaration, text, crate::generated::flags::symbol_flags::TYPE, None, true, false);
                            let spelled = self.atom_text(text);
                            if resolved != 0 || self.is_type_keyword_name(&spelled) {
                                let new_name = super::declared::utf16(&format!("arg{index}"));
                                let mut type_name = self.declaration_name_to_string(name);
                                if dots {
                                    type_name.extend(super::declared::utf16("[]"));
                                }
                                self.error_or_suggestion(strict, declaration, d::Parameter_has_a_name_but_no_type_Did_you_mean_0_Colon_1, &[&new_name, &type_name]);
                                return;
                            }
                        }
                    }
                }
                match (dots, strict) {
                    (true, true) => d::Rest_parameter_0_implicitly_has_an_any_type,
                    (true, false) => d::Rest_parameter_0_implicitly_has_an_any_type_but_a_better_type_may_be_inferred_from_usage,
                    (false, true) => d::Parameter_0_implicitly_has_an_1_type,
                    (false, false) => d::Parameter_0_implicitly_has_an_1_type_but_a_better_type_may_be_inferred_from_usage,
                }
            }
            k::BINDING_ELEMENT => {
                if !strict {
                    return;
                }
                d::Binding_element_0_implicitly_has_an_1_type
            }
            k::JS_DOC_FUNCTION_TYPE => {
                self.error(declaration, d::Function_type_which_lacks_return_type_annotation_implicitly_has_an_0_return_type, &[&type_text]);
                return;
            }
            k::JS_DOC_SIGNATURE => {
                if strict && self.kind(self.parent(declaration)) == k::JS_DOC_OVERLOAD_TAG {
                    self.unported("implicit return of a JSDoc overload");
                }
                return;
            }
            k::FUNCTION_DECLARATION
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION => {
                if strict && self.name(declaration).is_none() {
                    let message = if widening_kind == Some(3) {
                        d::Generator_implicitly_has_yield_type_0_Consider_supplying_a_return_type_annotation
                    } else {
                        d::Function_expression_which_lacks_return_type_annotation_implicitly_has_an_0_return_type
                    };
                    self.error(declaration, message, &[&type_text]);
                    return;
                }
                if !strict {
                    d::_0_implicitly_has_an_1_return_type_but_a_better_type_may_be_inferred_from_usage
                } else if widening_kind == Some(3) {
                    d::_0_which_lacks_return_type_annotation_implicitly_has_an_1_yield_type
                } else {
                    d::_0_which_lacks_return_type_annotation_implicitly_has_an_1_return_type
                }
            }
            k::MAPPED_TYPE => {
                if strict {
                    self.error(declaration, d::Mapped_object_type_implicitly_has_an_any_template_type, &[]);
                }
                return;
            }
            _ => {
                if strict {
                    d::Variable_0_implicitly_has_an_1_type
                } else {
                    d::Variable_0_implicitly_has_an_1_type_but_a_better_type_may_be_inferred_from_usage
                }
            }
        };
        let name = self.name_of_declaration(declaration);
        let name_text = self.declaration_name_to_string(name);
        self.error_or_suggestion(strict, declaration, message, &[&name_text, &type_text]);
    }

    /// Whether a parameter's name is one a type can be written with.
    fn is_type_keyword_name(&self, name: &str) -> bool {
        matches!(
            name,
            "any" | "asserts" | "assert" | "bigint" | "boolean" | "infer" | "intrinsic" | "is" | "keyof" | "never" | "number" | "object"
                | "readonly" | "string" | "symbol" | "undefined" | "unique" | "unknown" | "void"
        )
    }

    pub(crate) fn is_check_js_enabled_for_file(&self, file: u32) -> bool {
        let tree = &self.program.files[file as usize].tree;
        tree.check_js_directive.map_or(self.program.options.check_js == Some(true), |c| c.enabled)
    }

    /// `reportErrorsFromWidening`
    pub(crate) fn report_errors_from_widening_kind(&mut self, declaration: Node, t: TypeId, widening_kind: Option<u32>) {
        if self.program.options.no_implicit_any() && self.object_flags(t) & of::CONTAINS_WIDENING_TYPE != 0 {
            let report = match widening_kind {
                None => true,
                Some(kind) => {
                    self.is_function_like(declaration) && self.should_report_errors_from_widening_with_contextual_signature(declaration, kind)
                }
            };
            if report && !self.report_widening_errors_in_type(t) {
                self.report_implicit_any(declaration, t, widening_kind);
            }
        }
    }

    pub(crate) fn report_errors_from_widening(&mut self, declaration: Node, t: TypeId) {
        self.report_errors_from_widening_kind(declaration, t, None);
    }
}
