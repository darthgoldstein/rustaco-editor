//! Making types: intrinsics, literals, object types, type references and unions.

use std::rc::Rc;

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostics as d;

use super::data::*;
use super::Checker;
use crate::generated::flags::{object_flags, symbol_flags, type_flags, union_reduction};

/// The types every checker starts with, in the order TypeScript creates them.
#[derive(Default)]
pub struct Intrinsics {
    pub any: TypeId,
    pub auto: TypeId,
    pub wildcard: TypeId,
    pub blocked_string: TypeId,
    pub error: TypeId,
    pub unresolved: TypeId,
    pub non_inferrable_any: TypeId,
    pub intrinsic_marker: TypeId,
    pub unknown: TypeId,
    pub undefined: TypeId,
    pub undefined_widening: TypeId,
    pub missing: TypeId,
    pub undefined_or_missing: TypeId,
    pub optional: TypeId,
    pub null: TypeId,
    pub null_widening: TypeId,
    pub string: TypeId,
    pub number: TypeId,
    pub bigint: TypeId,
    pub false_: TypeId,
    pub regular_false: TypeId,
    pub true_: TypeId,
    pub regular_true: TypeId,
    pub boolean: TypeId,
    pub es_symbol: TypeId,
    pub void: TypeId,
    pub never: TypeId,
    pub silent_never: TypeId,
    pub implicit_never: TypeId,
    pub unreachable_never: TypeId,
    pub non_primitive: TypeId,
    pub string_or_number: TypeId,
    pub string_number_symbol: TypeId,
    pub number_or_big_int: TypeId,
    pub template_constraint: TypeId,
    pub numeric_string: TypeId,
    pub unique_literal: TypeId,
    pub empty_object: TypeId,
    pub empty_jsx_object: TypeId,
    pub empty_fresh_jsx_object: TypeId,
    pub empty_type_literal_symbol: SymbolId,
    pub empty_type_literal: TypeId,
    pub unknown_empty_object: TypeId,
    pub unknown_union: TypeId,
    pub empty_generic: TypeId,
    pub any_function: TypeId,
    pub no_constraint: TypeId,
    pub circular_constraint: TypeId,
    pub resolving_default: TypeId,
    pub marker_super: TypeId,
    pub marker_sub: TypeId,
    pub marker_other: TypeId,
    pub marker_super_for_check: TypeId,
    pub marker_sub_for_check: TypeId,
}

pub(crate) fn empty_type_data() -> TypeData {
    TypeData::Intrinsic { name: "", debug_name: "" }
}

impl<'p> Checker<'p> {
    pub(crate) fn create_type(&mut self, flags: u32) -> TypeId {
        self.types.push(Type {
            flags,
            object_flags: 0,
            symbol: 0,
            alias: None,
            data: empty_type_data(),
            widened: 0,
            resolved_base_constraint: 0,
            immediate_base_constraint: 0,
            restrictive_instantiation: 0,
            permissive_instantiation: 0,
            unique_literal_filled_instantiation: 0,
            constraint_cache: 0,
        });
        self.types.len() as TypeId
    }

    fn create_intrinsic_type(&mut self, kind: u32, name: &'static str, extra: u32, debug_name: &'static str) -> TypeId {
        let t = self.create_type(kind);
        let ty = self.ty_mut(t);
        ty.data = TypeData::Intrinsic { name, debug_name };
        ty.object_flags = extra
            | object_flags::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED
            | object_flags::IS_GENERIC_TYPE_COMPUTED
            | object_flags::IS_UNKNOWN_LIKE_UNION_COMPUTED
            | object_flags::IS_NEVER_INTERSECTION_COMPUTED;
        t
    }

    pub(crate) fn create_object_type(&mut self, flags_: u32, symbol: SymbolId) -> TypeId {
        let t = self.create_type(type_flags::OBJECT);
        let ty = self.ty_mut(t);
        ty.symbol = symbol;
        ty.object_flags = flags_;
        ty.data = TypeData::Object(Box::default());
        t
    }

    pub(crate) fn create_type_parameter(&mut self, symbol: SymbolId) -> TypeId {
        let t = self.create_type(type_flags::TYPE_PARAMETER);
        let ty = self.ty_mut(t);
        ty.symbol = symbol;
        ty.data = TypeData::TypeParameter(Box::default());
        t
    }

    pub(crate) fn object(&self, t: TypeId) -> &ObjectType {
        match &self.ty(t).data {
            TypeData::Object(o) => o,
            _ => panic!("not an object type"),
        }
    }

    pub(crate) fn object_mut(&mut self, t: TypeId) -> &mut ObjectType {
        match &mut self.ty_mut(t).data {
            TypeData::Object(o) => o,
            _ => panic!("not an object type"),
        }
    }

    pub(crate) fn type_parameter(&self, t: TypeId) -> &TypeParameter {
        match &self.ty(t).data {
            TypeData::TypeParameter(p) => p,
            _ => panic!("not a type parameter"),
        }
    }

    pub(crate) fn type_parameter_mut(&mut self, t: TypeId) -> &mut TypeParameter {
        match &mut self.ty_mut(t).data {
            TypeData::TypeParameter(p) => p,
            _ => panic!("not a type parameter"),
        }
    }

    /// The constituents of a union or intersection.
    pub(crate) fn types_of(&self, t: TypeId) -> Vec<TypeId> {
        match &self.ty(t).data {
            TypeData::Union(u) => u.types.clone(),
            TypeData::Intersection(i) => i.types.clone(),
            TypeData::TemplateLiteral { types, .. } => types.to_vec(),
            _ => panic!("not a union or intersection"),
        }
    }

    pub(crate) fn union(&self, t: TypeId) -> &UnionType {
        match &self.ty(t).data {
            TypeData::Union(u) => u,
            _ => panic!("not a union"),
        }
    }

    pub(crate) fn union_mut(&mut self, t: TypeId) -> &mut UnionType {
        match &mut self.ty_mut(t).data {
            TypeData::Union(u) => u,
            _ => panic!("not a union"),
        }
    }

    pub(crate) fn literal_value(&self, t: TypeId) -> Option<&LiteralValue> {
        match &self.ty(t).data {
            TypeData::Literal { value, .. } => Some(value),
            _ => None,
        }
    }

    pub(crate) fn intrinsic_name(&self, t: TypeId) -> &'static str {
        match &self.ty(t).data {
            TypeData::Intrinsic { name, .. } => name,
            _ if self.flags(t) & type_flags::BOOLEAN != 0 => "boolean",
            _ => "",
        }
    }

    pub(crate) fn create_intrinsic_types(&mut self) {
        let strict_null_checks = self.program.options.strict_null_checks();
        let exact_optional = self.program.options.exact_optional_property_types;
        let mut i = Intrinsics::default();
        use type_flags as tf;
        i.any = self.create_intrinsic_type(tf::ANY, "any", 0, "");
        i.auto = self.create_intrinsic_type(tf::ANY, "any", object_flags::NON_INFERRABLE_TYPE, "auto");
        i.wildcard = self.create_intrinsic_type(tf::ANY, "any", 0, "wildcard");
        i.blocked_string = self.create_intrinsic_type(tf::ANY, "any", 0, "blocked string");
        i.error = self.create_intrinsic_type(tf::ANY, "error", 0, "");
        i.unresolved = self.create_intrinsic_type(tf::ANY, "unresolved", 0, "");
        i.non_inferrable_any =
            self.create_intrinsic_type(tf::ANY, "any", object_flags::CONTAINS_WIDENING_TYPE, "non-inferrable");
        i.intrinsic_marker = self.create_intrinsic_type(tf::ANY, "intrinsic", 0, "");
        i.unknown = self.create_intrinsic_type(tf::UNKNOWN, "unknown", 0, "");
        i.undefined = self.create_intrinsic_type(tf::UNDEFINED, "undefined", 0, "");
        i.undefined_widening = if strict_null_checks {
            i.undefined
        } else {
            self.create_intrinsic_type(tf::UNDEFINED, "undefined", object_flags::CONTAINS_WIDENING_TYPE, "widening")
        };
        i.missing = self.create_intrinsic_type(tf::UNDEFINED, "undefined", 0, "missing");
        i.undefined_or_missing = if exact_optional { i.missing } else { i.undefined };
        i.optional = self.create_intrinsic_type(tf::UNDEFINED, "undefined", 0, "optional");
        i.null = self.create_intrinsic_type(tf::NULL, "null", 0, "");
        i.null_widening = if strict_null_checks {
            i.null
        } else {
            self.create_intrinsic_type(tf::NULL, "null", object_flags::CONTAINS_WIDENING_TYPE, "widening")
        };
        i.string = self.create_intrinsic_type(tf::STRING, "string", 0, "");
        i.number = self.create_intrinsic_type(tf::NUMBER, "number", 0, "");
        i.bigint = self.create_intrinsic_type(tf::BIG_INT, "bigint", 0, "");
        i.false_ = self.create_intrinsic_type(tf::BOOLEAN_LITERAL, "false", 0, "fresh");
        i.regular_false = self.create_intrinsic_type(tf::BOOLEAN_LITERAL, "false", 0, "");
        i.true_ = self.create_intrinsic_type(tf::BOOLEAN_LITERAL, "true", 0, "fresh");
        i.regular_true = self.create_intrinsic_type(tf::BOOLEAN_LITERAL, "true", 0, "");
        self.intrinsics = i;
        let boolean = self.get_union_type(&[self.intrinsics.regular_false, self.intrinsics.regular_true]);
        self.intrinsics.boolean = boolean;
        self.intrinsics.es_symbol = self.create_intrinsic_type(tf::ES_SYMBOL, "symbol", 0, "");
        self.intrinsics.void = self.create_intrinsic_type(tf::VOID, "void", 0, "");
        self.intrinsics.never = self.create_intrinsic_type(tf::NEVER, "never", 0, "");
        self.intrinsics.silent_never =
            self.create_intrinsic_type(tf::NEVER, "never", object_flags::NON_INFERRABLE_TYPE, "silent");
        self.intrinsics.implicit_never = self.create_intrinsic_type(tf::NEVER, "never", 0, "implicit");
        self.intrinsics.unreachable_never = self.create_intrinsic_type(tf::NEVER, "never", 0, "unreachable");
        self.intrinsics.non_primitive = self.create_intrinsic_type(tf::NON_PRIMITIVE, "object", 0, "");
        let (string, number, es_symbol, bigint, boolean, null, undefined) = (
            self.intrinsics.string,
            self.intrinsics.number,
            self.intrinsics.es_symbol,
            self.intrinsics.bigint,
            self.intrinsics.boolean,
            self.intrinsics.null,
            self.intrinsics.undefined,
        );
        self.intrinsics.string_or_number = self.get_union_type(&[string, number]);
        self.intrinsics.string_number_symbol = self.get_union_type(&[string, number, es_symbol]);
        self.intrinsics.number_or_big_int = self.get_union_type(&[number, bigint]);
        self.intrinsics.template_constraint = self.get_union_type(&[string, number, boolean, bigint, null, undefined]);
        let empty = self.names.empty;
        self.intrinsics.numeric_string = self.create_template_literal_type(vec![empty, empty], vec![number]);
        self.intrinsics.unique_literal = self.create_intrinsic_type(tf::NEVER, "never", 0, "unique literal");

        let empty_symbols = self.empty_symbols;
        let anonymous = |c: &mut Self| c.create_anonymous_type(0, empty_symbols, empty_list(), empty_list(), empty_list());
        self.intrinsics.empty_object = anonymous(self);
        self.intrinsics.empty_jsx_object = anonymous(self);
        let jsx = self.intrinsics.empty_jsx_object;
        self.ty_mut(jsx).object_flags |= object_flags::JSX_ATTRIBUTES;
        self.intrinsics.empty_fresh_jsx_object = anonymous(self);
        let jsx = self.intrinsics.empty_fresh_jsx_object;
        self.ty_mut(jsx).object_flags |= object_flags::JSX_ATTRIBUTES
            | object_flags::FRESH_LITERAL
            | object_flags::OBJECT_LITERAL
            | object_flags::CONTAINS_OBJECT_OR_ARRAY_LITERAL;
        let type_name = self.names.type_;
        let symbol = self.create_symbol(symbol_flags::TYPE_LITERAL, type_name);
        let members = self.create_symbol_table();
        self.sym(symbol).members = members;
        self.intrinsics.empty_type_literal_symbol = symbol;
        self.intrinsics.empty_type_literal =
            self.create_anonymous_type(symbol, empty_symbols, empty_list(), empty_list(), empty_list());
        self.intrinsics.unknown_empty_object = anonymous(self);
        self.intrinsics.unknown_union = if strict_null_checks {
            let parts = [undefined, null, self.intrinsics.unknown_empty_object];
            self.get_union_type(&parts)
        } else {
            self.intrinsics.unknown
        };
        self.intrinsics.empty_generic = anonymous(self);
        let generic = self.intrinsics.empty_generic;
        self.object_mut(generic).instantiations = Some(Default::default());
        self.intrinsics.any_function = anonymous(self);
        let function = self.intrinsics.any_function;
        self.ty_mut(function).object_flags |= object_flags::NON_INFERRABLE_TYPE;
        self.intrinsics.no_constraint = anonymous(self);
        self.intrinsics.circular_constraint = anonymous(self);
        self.intrinsics.resolving_default = anonymous(self);
        self.intrinsics.marker_super = self.create_type_parameter(0);
        self.intrinsics.marker_sub = self.create_type_parameter(0);
        let (sup, sub) = (self.intrinsics.marker_super, self.intrinsics.marker_sub);
        self.type_parameter_mut(sub).constraint = sup;
        self.intrinsics.marker_other = self.create_type_parameter(0);
        self.intrinsics.marker_super_for_check = self.create_type_parameter(0);
        self.intrinsics.marker_sub_for_check = self.create_type_parameter(0);
        let (sup, sub) = (self.intrinsics.marker_super_for_check, self.intrinsics.marker_sub_for_check);
        self.type_parameter_mut(sub).constraint = sup;
    }

    pub(crate) fn create_template_literal_type(&mut self, texts: Vec<Atom>, types: Vec<TypeId>) -> TypeId {
        let t = self.create_type(type_flags::TEMPLATE_LITERAL);
        self.ty_mut(t).data = TypeData::TemplateLiteral { texts: texts.into(), types: types.into() };
        t
    }

    /// `isReservedMemberName`.
    pub(crate) fn is_reserved_member_name(&self, name: Atom) -> bool {
        let text = self.atoms.get(name);
        text.len() >= 3
            && text[0] == u16::from(b'_')
            && text[1] == u16::from(b'_')
            && text[2] != u16::from(b'_')
            && text[2] != u16::from(b'@')
            && text[2] != u16::from(b'#')
    }

    pub(crate) fn symbol_is_value(&mut self, symbol: SymbolId) -> bool {
        let flags = self.symbol(symbol).flags;
        flags & symbol_flags::VALUE != 0
            || (flags & symbol_flags::ALIAS != 0 && self.get_symbol_flags(symbol) & symbol_flags::VALUE != 0)
    }

    pub(crate) fn get_named_members(&mut self, members: TableId) -> List<SymbolId> {
        let entries: Vec<(Atom, SymbolId)> = self.tables[members as usize].entries.iter().map(|(&a, &s)| (a, s)).collect();
        let mut result = Vec::new();
        for (name, symbol) in entries {
            if !self.is_reserved_member_name(name) && self.symbol_is_value(symbol) {
                result.push(symbol);
            }
        }
        result.into()
    }

    pub(crate) fn set_structured_type_members(
        &mut self,
        t: TypeId,
        members: TableId,
        call_signatures: List<SignatureId>,
        construct_signatures: List<SignatureId>,
        index_infos: List<IndexInfoId>,
    ) -> Rc<Resolved> {
        let properties = if members != self.empty_symbols { self.get_named_members(members) } else { empty_list() };
        let resolved = Rc::new(Resolved { members, properties, call_signatures, construct_signatures, index_infos });
        match &mut self.ty_mut(t).data {
            TypeData::Object(o) => o.resolved = Some(resolved.clone()),
            TypeData::Union(u) => u.resolved = Some(resolved.clone()),
            TypeData::Intersection(i) => i.resolved = Some(resolved.clone()),
            _ => panic!("not a structured type"),
        }
        resolved
    }

    /// `getGlobalESSymbolType` and `getGlobalBigIntType`: the empty object type without the global.
    pub(crate) fn get_global_es_symbol_type(&mut self) -> TypeId {
        let t = self.get_global_type_or_zero("Symbol", 0);
        if t != 0 {
            t
        } else {
            self.intrinsics.empty_object
        }
    }

    pub(crate) fn get_global_big_int_type(&mut self) -> TypeId {
        let t = self.get_global_type_or_zero("BigInt", 0);
        if t != 0 {
            t
        } else {
            self.intrinsics.empty_object
        }
    }

    pub(crate) fn create_anonymous_type(
        &mut self,
        symbol: SymbolId,
        members: TableId,
        call_signatures: List<SignatureId>,
        construct_signatures: List<SignatureId>,
        index_infos: List<IndexInfoId>,
    ) -> TypeId {
        let t = self.create_object_type(object_flags::ANONYMOUS, symbol);
        self.set_structured_type_members(t, members, call_signatures, construct_signatures, index_infos);
        t
    }

    /// `getTypeListId`.
    pub(crate) fn type_list_id(types: &[TypeId]) -> String {
        let mut result = String::new();
        let mut i = 0;
        while i < types.len() {
            let start = types[i];
            let mut count = 1;
            while i + count < types.len() && types[i + count] == start + count as u32 {
                count += 1;
            }
            if !result.is_empty() {
                result.push(',');
            }
            result.push_str(&start.to_string());
            if count > 1 {
                result.push(':');
                result.push_str(&count.to_string());
            }
            i += count;
        }
        result
    }

    pub(crate) fn alias_id(alias_symbol: SymbolId, alias_type_arguments: Option<&[TypeId]>) -> String {
        if alias_symbol == 0 {
            return String::new();
        }
        match alias_type_arguments {
            Some(args) => format!("@{alias_symbol}:{}", Self::type_list_id(args)),
            None => format!("@{alias_symbol}"),
        }
    }

    pub(crate) fn propagating_flags_of_types(&self, types: &[TypeId], exclude_kinds: u32) -> u32 {
        let mut result = 0;
        for &t in types {
            if self.flags(t) & exclude_kinds == 0 {
                result |= self.object_flags(t);
            }
        }
        result & object_flags::PROPAGATING_FLAGS
    }

    pub(crate) fn create_type_reference(&mut self, target: TypeId, type_arguments: Option<List<TypeId>>) -> TypeId {
        let id = Self::type_list_id(type_arguments.as_deref().unwrap_or(&[]));
        if let Some(&t) = self.object(target).instantiations.as_ref().and_then(|m| m.get(&id)) {
            return t;
        }
        let symbol = self.ty(target).symbol;
        let t = self.create_object_type(object_flags::REFERENCE, symbol);
        self.object_mut(target).instantiations.get_or_insert_with(Default::default).insert(id, t);
        if let Some(args) = &type_arguments {
            let flags = self.propagating_flags_of_types(args, 0);
            self.ty_mut(t).object_flags |= flags;
        }
        let o = self.object_mut(t);
        o.target = target;
        o.resolved_type_arguments = type_arguments;
        t
    }

    // Literal types.

    pub(crate) fn create_literal_type(&mut self, flags: u32, value: LiteralValue, symbol: SymbolId, regular: TypeId) -> TypeId {
        let t = self.create_type(flags);
        let regular = if regular == 0 { t } else { regular };
        let ty = self.ty_mut(t);
        ty.symbol = symbol;
        ty.data = TypeData::Literal { value, fresh: 0, regular };
        t
    }

    pub(crate) fn get_fresh_type_of_literal_type(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & type_flags::FRESHABLE == 0 {
            return t;
        }
        if let Some(&(fresh, _)) = self.computed_enum_types.get(&t) {
            return fresh;
        }
        match &self.ty(t).data {
            TypeData::Literal { fresh, value, .. } => {
                if *fresh != 0 {
                    return *fresh;
                }
                let (value, flags, symbol) = (value.clone(), self.flags(t), self.ty(t).symbol);
                let fresh = self.create_literal_type(flags, value, symbol, t);
                if let TypeData::Literal { fresh: f, .. } = &mut self.ty_mut(fresh).data {
                    *f = fresh;
                }
                if let TypeData::Literal { fresh: f, .. } = &mut self.ty_mut(t).data {
                    *f = fresh;
                }
                fresh
            }
            _ => {
                // `true` and `false`.
                let i = &self.intrinsics;
                if t == i.regular_false || t == i.false_ {
                    i.false_
                } else {
                    i.true_
                }
            }
        }
    }

    pub(crate) fn get_regular_type_of_literal_type(&mut self, t: TypeId) -> TypeId {
        if let Some(&(_, regular)) = self.computed_enum_types.get(&t) {
            return regular;
        }
        let flags = self.flags(t);
        if flags & type_flags::FRESHABLE != 0 {
            return match &self.ty(t).data {
                TypeData::Literal { regular, .. } => *regular,
                _ => {
                    let i = &self.intrinsics;
                    if t == i.false_ || t == i.regular_false {
                        i.regular_false
                    } else {
                        i.regular_true
                    }
                }
            };
        }
        if flags & type_flags::UNION != 0 {
            let cached = self.union(t).regular_type;
            if cached != 0 {
                return cached;
            }
            let regular = self.map_type(t, |c, t| c.get_regular_type_of_literal_type(t));
            self.union_mut(t).regular_type = regular;
            return regular;
        }
        t
    }

    pub(crate) fn is_fresh_literal_type(&self, t: TypeId) -> bool {
        if self.flags(t) & type_flags::FRESHABLE == 0 {
            return false;
        }
        match &self.ty(t).data {
            TypeData::Literal { fresh, .. } => *fresh == t,
            _ => t == self.intrinsics.true_ || t == self.intrinsics.false_,
        }
    }

    pub(crate) fn get_string_literal_type(&mut self, value: Atom) -> TypeId {
        if let Some(&t) = self.string_literal_types.get(&value) {
            return t;
        }
        let t = self.create_literal_type(type_flags::STRING_LITERAL, LiteralValue::String(value), 0, 0);
        self.string_literal_types.insert(value, t);
        t
    }

    pub(crate) fn get_number_literal_type(&mut self, value: f64) -> TypeId {
        // `Map` keys compare by SameValueZero: -0 is 0 and every NaN is the same.
        let key = if value == 0.0 { 0 } else if value.is_nan() { f64::NAN.to_bits() } else { value.to_bits() };
        if let Some(&t) = self.number_literal_types.get(&key) {
            return t;
        }
        let t = self.create_literal_type(type_flags::NUMBER_LITERAL, LiteralValue::Number(value), 0, 0);
        self.number_literal_types.insert(key, t);
        t
    }

    pub(crate) fn get_big_int_literal_type(&mut self, negative: bool, base10: Atom) -> TypeId {
        let negative = negative && self.atoms.get(base10) != [u16::from(b'0')];
        if let Some(&t) = self.big_int_literal_types.get(&(negative, base10)) {
            return t;
        }
        let t = self.create_literal_type(type_flags::BIG_INT_LITERAL, LiteralValue::BigInt(negative, base10), 0, 0);
        self.big_int_literal_types.insert((negative, base10), t);
        t
    }

    // Unions.

    pub(crate) fn map_type(&mut self, t: TypeId, mut f: impl FnMut(&mut Self, TypeId) -> TypeId) -> TypeId {
        self.map_type_worker(t, &mut f, false)
    }

    /// `mapTypeWithAlias`.
    pub(crate) fn map_type_with_alias(
        &mut self,
        t: TypeId,
        mut f: impl FnMut(&mut Self, TypeId) -> TypeId,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        if self.flags(t) & type_flags::UNION != 0 && alias_symbol != 0 {
            let types: Vec<TypeId> = self.types_of(t).into_iter().map(|part| f(self, part)).collect();
            self.get_union_type_ex(&types, union_reduction::LITERAL, alias_symbol, alias_type_arguments, 0)
        } else {
            self.map_type(t, f)
        }
    }

    pub(crate) fn map_type_worker(
        &mut self,
        t: TypeId,
        f: &mut dyn FnMut(&mut Self, TypeId) -> TypeId,
        no_reductions: bool,
    ) -> TypeId {
        if self.flags(t) & type_flags::NEVER != 0 {
            return t;
        }
        if self.flags(t) & type_flags::UNION == 0 {
            return f(self, t);
        }
        let origin = self.union(t).origin;
        let types = if origin != 0 && self.flags(origin) & type_flags::UNION != 0 {
            self.types_of(origin)
        } else {
            self.types_of(t)
        };
        let mut mapped = Vec::new();
        let mut changed = false;
        for s in types {
            let m = if self.flags(s) & type_flags::UNION != 0 { self.map_type_worker(s, f, no_reductions) } else { f(self, s) };
            changed |= s != m;
            if m != 0 {
                mapped.push(m);
            }
        }
        if !changed {
            return t;
        }
        let reduction = if no_reductions { union_reduction::NONE } else { union_reduction::LITERAL };
        if mapped.is_empty() {
            0
        } else {
            self.get_union_type_ex(&mapped, reduction, 0, None, 0)
        }
    }

    pub(crate) fn get_union_type(&mut self, types: &[TypeId]) -> TypeId {
        self.get_union_type_ex(types, union_reduction::LITERAL, 0, None, 0)
    }

    pub(crate) fn get_union_type_ex(
        &mut self,
        types: &[TypeId],
        reduction: u32,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
        origin: TypeId,
    ) -> TypeId {
        if types.is_empty() {
            return self.intrinsics.never;
        }
        if types.len() == 1 {
            return types[0];
        }
        if types.len() == 2
            && origin == 0
            && (self.flags(types[0]) & type_flags::UNION != 0 || self.flags(types[1]) & type_flags::UNION != 0)
        {
            let infix = match reduction {
                union_reduction::NONE => "N",
                union_reduction::SUBTYPE => "S",
                _ => "L",
            };
            let index = usize::from(types[0] > types[1]);
            let id = format!(
                "{}{infix}{}{}",
                types[index],
                types[1 - index],
                Self::alias_id(alias_symbol, alias_type_arguments.as_deref())
            );
            if let Some(&t) = self.union_of_union_types.get(&id) {
                return t;
            }
            let t = self.get_union_type_worker(types, reduction, alias_symbol, alias_type_arguments, 0);
            self.union_of_union_types.insert(id, t);
            return t;
        }
        self.get_union_type_worker(types, reduction, alias_symbol, alias_type_arguments, origin)
    }

    fn add_type_to_union(&mut self, set: &mut Vec<TypeId>, mut includes: u32, t: TypeId) -> u32 {
        let flags = self.flags(t);
        if flags & type_flags::NEVER == 0 {
            includes |= flags & type_flags::INCLUDES_MASK;
            if flags & type_flags::INSTANTIABLE != 0 {
                includes |= type_flags::INCLUDES_INSTANTIABLE;
            }
            if flags & type_flags::INTERSECTION != 0 && self.object_flags(t) & object_flags::IS_CONSTRAINED_TYPE_VARIABLE != 0 {
                includes |= type_flags::INCLUDES_CONSTRAINED_TYPE_VARIABLE;
            }
            if t == self.intrinsics.wildcard {
                includes |= type_flags::INCLUDES_WILDCARD;
            }
            if self.is_error_type(t) {
                includes |= type_flags::INCLUDES_ERROR;
            }
            if !self.program.options.strict_null_checks() && flags & type_flags::NULLABLE != 0 {
                if self.object_flags(t) & object_flags::CONTAINS_WIDENING_TYPE == 0 {
                    includes |= type_flags::INCLUDES_NON_WIDENING_TYPE;
                }
            } else if let Err(at) = set.binary_search(&t) {
                set.insert(at, t);
            }
        }
        includes
    }

    pub(crate) fn is_error_type(&self, t: TypeId) -> bool {
        t == self.intrinsics.error || (self.flags(t) & type_flags::ANY != 0 && self.ty(t).alias.is_some())
    }

    fn is_named_union_type(&self, t: TypeId) -> bool {
        self.flags(t) & type_flags::UNION != 0 && (self.ty(t).alias.is_some() || self.union(t).origin != 0)
    }

    fn add_types_to_union(&mut self, set: &mut Vec<TypeId>, mut includes: u32, types: &[TypeId]) -> u32 {
        let mut last = 0;
        for &t in types {
            if t != last {
                includes = if self.flags(t) & type_flags::UNION != 0 {
                    let named = if self.is_named_union_type(t) { type_flags::UNION } else { 0 };
                    let nested = self.types_of(t);
                    self.add_types_to_union(set, includes | named, &nested)
                } else {
                    self.add_type_to_union(set, includes, t)
                };
                last = t;
            }
        }
        includes
    }

    fn remove_redundant_literal_types(&mut self, types: &mut Vec<TypeId>, includes: u32, reduce_void_undefined: bool) {
        use type_flags as tf;
        let mut i = types.len();
        while i > 0 {
            i -= 1;
            let t = types[i];
            let flags = self.flags(t);
            let remove = flags & (tf::STRING_LITERAL | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0 && includes & tf::STRING != 0
                || flags & tf::NUMBER_LITERAL != 0 && includes & tf::NUMBER != 0
                || flags & tf::BIG_INT_LITERAL != 0 && includes & tf::BIG_INT != 0
                || flags & tf::UNIQUE_ES_SYMBOL != 0 && includes & tf::ES_SYMBOL != 0
                || reduce_void_undefined && flags & tf::UNDEFINED != 0 && includes & tf::VOID != 0
                || self.is_fresh_literal_type(t) && {
                    let regular = self.get_regular_type_of_literal_type(t);
                    types.binary_search(&regular).is_ok()
                };
            if remove {
                types.remove(i);
            }
        }
    }

    fn add_named_unions(&mut self, named: &mut Vec<TypeId>, types: &[TypeId]) {
        for &t in types {
            if self.flags(t) & type_flags::UNION != 0 {
                let origin = self.union(t).origin;
                if self.ty(t).alias.is_some() || (origin != 0 && self.flags(origin) & type_flags::UNION == 0) {
                    if !named.contains(&t) {
                        named.push(t);
                    }
                } else if origin != 0 && self.flags(origin) & type_flags::UNION != 0 {
                    let nested = self.types_of(origin);
                    self.add_named_unions(named, &nested);
                }
            }
        }
    }

    /// `insertType`: into a list ordered by id.
    pub(crate) fn insert_type(types: &mut Vec<TypeId>, t: TypeId) -> bool {
        match types.binary_search(&t) {
            Ok(_) => false,
            Err(at) => {
                types.insert(at, t);
                true
            }
        }
    }

    fn get_union_type_worker(
        &mut self,
        types: &[TypeId],
        reduction: u32,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
        mut origin: TypeId,
    ) -> TypeId {
        use type_flags as tf;
        let mut set = Vec::new();
        let includes = self.add_types_to_union(&mut set, 0, types);
        if reduction != union_reduction::NONE {
            if includes & tf::ANY_OR_UNKNOWN != 0 {
                return if includes & tf::ANY != 0 {
                    if includes & tf::INCLUDES_WILDCARD != 0 {
                        self.intrinsics.wildcard
                    } else if includes & tf::INCLUDES_ERROR != 0 {
                        self.intrinsics.error
                    } else {
                        self.intrinsics.any
                    }
                } else {
                    self.intrinsics.unknown
                };
            }
            if includes & tf::UNDEFINED != 0
                && set.len() >= 2
                && set[0] == self.intrinsics.undefined
                && set[1] == self.intrinsics.missing
            {
                set.remove(1);
            }
            if includes & (tf::ENUM | tf::LITERAL | tf::UNIQUE_ES_SYMBOL | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0
                || includes & tf::VOID != 0 && includes & tf::UNDEFINED != 0
            {
                self.remove_redundant_literal_types(&mut set, includes, reduction & union_reduction::SUBTYPE != 0);
            }
            if includes & tf::STRING_LITERAL != 0 && includes & (tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0 {
                self.remove_string_literals_matched_by_template_literals(&mut set);
            }
            if includes & tf::INCLUDES_CONSTRAINED_TYPE_VARIABLE != 0 {
                self.remove_constrained_type_variables(&mut set);
            }
            if reduction == union_reduction::SUBTYPE {
                match self.remove_subtypes(set, includes & tf::OBJECT != 0) {
                    Some(reduced) => set = reduced,
                    None => return self.intrinsics.error,
                }
            }
            if set.is_empty() {
                return if includes & tf::NULL != 0 {
                    if includes & tf::INCLUDES_NON_WIDENING_TYPE != 0 {
                        self.intrinsics.null
                    } else {
                        self.intrinsics.null_widening
                    }
                } else if includes & tf::UNDEFINED != 0 {
                    if includes & tf::INCLUDES_NON_WIDENING_TYPE != 0 {
                        self.intrinsics.undefined
                    } else {
                        self.intrinsics.undefined_widening
                    }
                } else {
                    self.intrinsics.never
                };
            }
        }
        if origin == 0 && includes & tf::UNION != 0 {
            let mut named = Vec::new();
            self.add_named_unions(&mut named, types);
            let mut reduced = Vec::new();
            for &t in &set {
                if !named.iter().any(|&u| self.union(u).types.binary_search(&t).is_ok()) {
                    reduced.push(t);
                }
            }
            if alias_symbol == 0 && named.len() == 1 && reduced.is_empty() {
                return named[0];
            }
            let named_count: usize = named.iter().map(|&u| self.union(u).types.len()).sum();
            if named_count + reduced.len() == set.len() {
                for &t in &named {
                    Self::insert_type(&mut reduced, t);
                }
                origin = self.create_origin_union(reduced);
            }
        }
        let object_flags_ = (if includes & tf::NOT_PRIMITIVE_UNION != 0 { 0 } else { object_flags::PRIMITIVE_UNION })
            | (if includes & tf::INTERSECTION != 0 { object_flags::CONTAINS_INTERSECTIONS } else { 0 });
        self.get_union_type_from_sorted_list(set, object_flags_, alias_symbol, alias_type_arguments, origin)
    }

    /// An origin type: a union that only records how a type was written. TypeScript makes it
    /// without counting it, and nothing sorts it, so its id never shows.
    pub(crate) fn create_origin_union(&mut self, types: Vec<TypeId>) -> TypeId {
        let t = self.create_type(type_flags::UNION);
        self.ty_mut(t).data = TypeData::Union(Box::new(UnionType { types, ..Default::default() }));
        t
    }

    pub(crate) fn get_union_type_from_sorted_list(
        &mut self,
        types: Vec<TypeId>,
        precomputed_object_flags: u32,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
        origin: TypeId,
    ) -> TypeId {
        if types.is_empty() {
            return self.intrinsics.never;
        }
        if types.len() == 1 {
            return types[0];
        }
        let key = if origin == 0 {
            Self::type_list_id(&types)
        } else if self.flags(origin) & type_flags::UNION != 0 {
            format!("|{}", Self::type_list_id(&self.types_of(origin)))
        } else if self.flags(origin) & type_flags::INTERSECTION != 0 {
            format!("&{}", Self::type_list_id(&self.types_of(origin)))
        } else {
            let TypeData::Index { type_, .. } = self.ty(origin).data else { panic!("bad origin") };
            format!("#{type_}|{}", Self::type_list_id(&types))
        };
        let id = key + &Self::alias_id(alias_symbol, alias_type_arguments.as_deref());
        if let Some(&t) = self.union_types.get(&id) {
            return t;
        }
        let flags = self.propagating_flags_of_types(&types, type_flags::NULLABLE);
        let t = self.create_type(type_flags::UNION);
        let is_boolean = types.len() == 2
            && self.flags(types[0]) & type_flags::BOOLEAN_LITERAL != 0
            && self.flags(types[1]) & type_flags::BOOLEAN_LITERAL != 0;
        let ty = self.ty_mut(t);
        ty.object_flags = precomputed_object_flags | flags;
        ty.data = TypeData::Union(Box::new(UnionType { types, origin, ..Default::default() }));
        if alias_symbol != 0 {
            ty.alias = Some(Rc::new(Alias { symbol: alias_symbol, type_arguments: alias_type_arguments }));
        }
        if is_boolean {
            ty.flags |= type_flags::BOOLEAN;
        }
        self.union_types.insert(id, t);
        t
    }

    pub(crate) fn report_error_global_type(&mut self, node: Node, message: rustaco_ts_syntax::diagnostic::Message, args: &[&[u16]]) {
        let _ = d::Global_type_0_must_be_a_class_or_interface_type;
        self.error(node, message, args);
    }
}
