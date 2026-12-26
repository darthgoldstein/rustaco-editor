//! `CompilerOptions`, as far as a language service in the browser reads them, with TypeScript's
//! computed values (`computedOptions` in `utilities.ts`).

/// The options a host sets. `None` is an option that is not set.
#[derive(Clone, Debug, Default)]
pub struct CompilerOptions {
    pub target: Option<u32>,
    pub module: Option<u32>,
    pub module_resolution: Option<u32>,
    pub module_detection: Option<u32>,
    pub jsx: Option<u32>,
    pub lib: Option<Vec<String>>,
    pub types: Option<Vec<String>>,
    pub strict: Option<bool>,
    pub no_implicit_any: Option<bool>,
    pub no_implicit_this: Option<bool>,
    pub strict_null_checks: Option<bool>,
    pub strict_function_types: Option<bool>,
    pub strict_bind_call_apply: Option<bool>,
    pub strict_property_initialization: Option<bool>,
    pub strict_builtin_iterator_return: Option<bool>,
    pub use_unknown_in_catch_variables: Option<bool>,
    pub always_strict: Option<bool>,
    pub allow_js: Option<bool>,
    pub check_js: Option<bool>,
    pub no_lib: bool,
    pub no_resolve: bool,
    pub allow_non_ts_extensions: bool,
    pub experimental_decorators: bool,
    pub emit_decorator_metadata: bool,
    pub es_module_interop: Option<bool>,
    pub allow_synthetic_default_imports: Option<bool>,
    pub isolated_modules: bool,
    pub verbatim_module_syntax: bool,
    pub preserve_const_enums: bool,
    pub use_define_for_class_fields: Option<bool>,
    pub exact_optional_property_types: bool,
    pub no_unchecked_indexed_access: bool,
    pub no_property_access_from_index_signature: bool,
    pub no_implicit_returns: bool,
    pub no_implicit_override: bool,
    pub no_error_truncation: bool,
    pub no_unused_locals: bool,
    pub no_unused_parameters: bool,
    pub no_fallthrough_cases_in_switch: bool,
    pub allow_unreachable_code: Option<bool>,
    pub allow_unused_labels: Option<bool>,
    pub no_unchecked_side_effect_imports: bool,
    pub allow_umd_global_access: bool,
    pub resolve_json_module: Option<bool>,
    pub skip_lib_check: bool,
    pub skip_default_lib_check: bool,
    pub max_node_module_js_depth: Option<u32>,
    pub suppress_excess_property_errors: bool,
    pub suppress_implicit_any_index_errors: bool,
    pub no_strict_generic_checks: bool,
    pub downlevel_iteration: bool,
    pub erasable_syntax_only: bool,
    pub import_helpers: bool,
    pub jsx_import_source: Option<String>,
    pub jsx_factory: Option<String>,
    pub jsx_fragment_factory: Option<String>,
    pub react_namespace: Option<String>,
}

pub const TARGET_ES3: u32 = 0;
pub const TARGET_ES5: u32 = 1;
pub const TARGET_ES2015: u32 = 2;
pub const TARGET_ES2022: u32 = 9;
pub const TARGET_ESNEXT: u32 = 99;

pub const MODULE_NONE: u32 = 0;
pub const MODULE_COMMONJS: u32 = 1;
pub const MODULE_ES2015: u32 = 5;
pub const MODULE_ES2020: u32 = 6;
pub const MODULE_ESNEXT: u32 = 99;
pub const MODULE_NODE16: u32 = 100;
pub const MODULE_NODENEXT: u32 = 199;
pub const MODULE_PRESERVE: u32 = 200;

pub const RESOLUTION_CLASSIC: u32 = 1;
pub const RESOLUTION_NODE10: u32 = 2;

pub const JSX_PRESERVE: u32 = 1;
pub const JSX_REACT: u32 = 2;
pub const JSX_REACT_NATIVE: u32 = 3;
pub const JSX_REACT_JSX: u32 = 4;
pub const JSX_REACT_JSXDEV: u32 = 5;

impl CompilerOptions {
    fn strict_value(&self, value: Option<bool>) -> bool {
        value.unwrap_or(self.strict.unwrap_or(false))
    }

    pub fn emit_script_target(&self) -> u32 {
        match self.target.filter(|&t| t != TARGET_ES3) {
            Some(target) => target,
            None => match self.module {
                Some(100 | 101) => 9,
                Some(102) => 10,
                Some(199) => 99,
                _ => 1,
            },
        }
    }

    pub fn emit_module_kind(&self) -> u32 {
        self.module.unwrap_or(if self.emit_script_target() >= TARGET_ES2015 { MODULE_ES2015 } else { MODULE_COMMONJS })
    }

    pub fn emit_module_resolution_kind(&self) -> u32 {
        self.module_resolution.unwrap_or(match self.emit_module_kind() {
            MODULE_COMMONJS => RESOLUTION_NODE10,
            100..=102 => 3,
            199 => 99,
            200 => 100,
            _ => RESOLUTION_CLASSIC,
        })
    }

    pub fn emit_module_detection_kind(&self) -> u32 {
        self.module_detection.unwrap_or(if (100..=199).contains(&self.emit_module_kind()) { 3 } else { 2 })
    }

    pub fn isolated_modules(&self) -> bool {
        self.isolated_modules || self.verbatim_module_syntax
    }

    pub fn es_module_interop(&self) -> bool {
        self.es_module_interop.unwrap_or(matches!(self.emit_module_kind(), 100..=102 | 199 | 200))
    }

    pub fn allow_synthetic_default_imports(&self) -> bool {
        self.allow_synthetic_default_imports.unwrap_or(
            self.es_module_interop() || self.emit_module_kind() == 4 || self.emit_module_resolution_kind() == 100,
        )
    }

    pub fn allow_js(&self) -> bool {
        self.allow_js.unwrap_or(self.check_js.unwrap_or(false))
    }

    pub fn preserve_const_enums(&self) -> bool {
        self.preserve_const_enums || self.isolated_modules()
    }

    pub fn use_define_for_class_fields(&self) -> bool {
        self.use_define_for_class_fields.unwrap_or(self.emit_script_target() >= TARGET_ES2022)
    }

    pub fn emit_standard_class_fields(&self) -> bool {
        self.use_define_for_class_fields != Some(false) && self.emit_script_target() >= TARGET_ES2022
    }

    pub fn strict_null_checks(&self) -> bool {
        self.strict_value(self.strict_null_checks)
    }
    pub fn strict_function_types(&self) -> bool {
        self.strict_value(self.strict_function_types)
    }
    pub fn strict_bind_call_apply(&self) -> bool {
        self.strict_value(self.strict_bind_call_apply)
    }
    pub fn strict_property_initialization(&self) -> bool {
        self.strict_value(self.strict_property_initialization)
    }
    pub fn strict_builtin_iterator_return(&self) -> bool {
        self.strict_value(self.strict_builtin_iterator_return)
    }
    pub fn no_implicit_any(&self) -> bool {
        self.strict_value(self.no_implicit_any)
    }
    pub fn no_implicit_this(&self) -> bool {
        self.strict_value(self.no_implicit_this)
    }
    pub fn use_unknown_in_catch_variables(&self) -> bool {
        self.strict_value(self.use_unknown_in_catch_variables)
    }
    pub fn always_strict(&self) -> bool {
        self.strict_value(self.always_strict)
    }
}
