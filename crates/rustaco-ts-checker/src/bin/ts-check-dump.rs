//! Runs the checker over the cases of `tests/conformance/ts-check-run.cjs`: one line of standard
//! input per case, `feature\toptions\troots\tlibDirectory`, and one line of output.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};

use rustaco_ts_checker::checker::Checker;
use rustaco_ts_checker::diagnostics::{flatten, Diagnostic};
use rustaco_ts_checker::options::CompilerOptions;
use rustaco_ts_checker::program::{Host, Program};

struct FileHost {
    files: HashMap<String, String>,
    lib_directory: String,
    cache: RefCell<HashMap<String, Option<Vec<u16>>>>,
}

impl Host for FileHost {
    fn read(&self, file_name: &str) -> Option<Vec<u16>> {
        if let Some(cached) = self.cache.borrow().get(file_name) {
            return cached.clone();
        }
        let path = match self.files.get(file_name) {
            Some(path) => Some(path.clone()),
            // Monaco's worker also finds a lib file by its short name.
            None if !file_name.contains('/') => {
                let plain = format!("{}/{file_name}", self.lib_directory);
                if std::path::Path::new(&plain).exists() {
                    Some(plain)
                } else {
                    Some(format!("{}/lib.{file_name}.d.ts", self.lib_directory))
                }
            }
            None => None,
        };
        let text = path.and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.encode_utf16().collect::<Vec<u16>>());
        self.cache.borrow_mut().insert(file_name.to_string(), text.clone());
        text
    }
}

fn options(list: &str) -> CompilerOptions {
    let mut o = CompilerOptions { target: Some(99), allow_non_ts_extensions: true, ..Default::default() };
    for pair in list.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, "true"));
        let flag = value == "true";
        let number = value.parse::<u32>().ok();
        match name {
            "target" => o.target = number,
            "module" => o.module = number,
            "moduleResolution" => o.module_resolution = number,
            "moduleDetection" => o.module_detection = number,
            "jsx" => o.jsx = number,
            "jsxImportSource" => o.jsx_import_source = Some(value.to_string()),
            "jsxFactory" => o.jsx_factory = Some(value.to_string()),
            "jsxFragmentFactory" => o.jsx_fragment_factory = Some(value.to_string()),
            "reactNamespace" => o.react_namespace = Some(value.to_string()),
            "lib" => o.lib = Some(value.split(',').map(str::to_string).collect()),
            "strict" => o.strict = Some(flag),
            "noImplicitAny" => o.no_implicit_any = Some(flag),
            "noImplicitThis" => o.no_implicit_this = Some(flag),
            "strictNullChecks" => o.strict_null_checks = Some(flag),
            "strictFunctionTypes" => o.strict_function_types = Some(flag),
            "strictBindCallApply" => o.strict_bind_call_apply = Some(flag),
            "strictPropertyInitialization" => o.strict_property_initialization = Some(flag),
            "alwaysStrict" => o.always_strict = Some(flag),
            "allowJs" => o.allow_js = Some(flag),
            "checkJs" => o.check_js = Some(flag),
            "noLib" => o.no_lib = flag,
            "noResolve" => o.no_resolve = flag,
            "experimentalDecorators" => o.experimental_decorators = flag,
            "esModuleInterop" => o.es_module_interop = Some(flag),
            "allowSyntheticDefaultImports" => o.allow_synthetic_default_imports = Some(flag),
            "isolatedModules" => o.isolated_modules = flag,
            "useDefineForClassFields" => o.use_define_for_class_fields = Some(flag),
            "exactOptionalPropertyTypes" => o.exact_optional_property_types = flag,
            "noUncheckedIndexedAccess" => o.no_unchecked_indexed_access = flag,
            "noImplicitReturns" => o.no_implicit_returns = flag,
            "erasableSyntaxOnly" => o.erasable_syntax_only = flag,
            "noImplicitOverride" => o.no_implicit_override = flag,
            "noErrorTruncation" => o.no_error_truncation = flag,
            "noUnusedLocals" => o.no_unused_locals = flag,
            "noUnusedParameters" => o.no_unused_parameters = flag,
            "noFallthroughCasesInSwitch" => o.no_fallthrough_cases_in_switch = flag,
            "noPropertyAccessFromIndexSignature" => o.no_property_access_from_index_signature = flag,
            "skipLibCheck" => o.skip_lib_check = flag,
            other => panic!("unknown option {other}"),
        }
    }
    o
}

/// Every global symbol as `name:flags:declarations`, by name.
fn globals(checker: &Checker) -> String {
    let mut all: Vec<String> = checker.tables[checker.globals as usize]
        .entries
        .iter()
        .filter_map(|(&name, &symbol)| {
            let name = checker.atom_text(name);
            let reserved = name.starts_with("__") && !matches!(name.as_bytes().get(2), Some(b'_' | b'@' | b'#'));
            let symbol = &checker.symbols[symbol as usize];
            (!reserved).then(|| format!("{name}:{}:{}", symbol.flags, symbol.declarations.len()))
        })
        .collect();
    all.sort();
    all.join(" ")
}

/// `JSON.stringify` of a string.
fn json_string(units: &[u16], out: &mut String) {
    out.push('"');
    let mut chars = char::decode_utf16(units.iter().copied()).peekable();
    while let Some(c) = chars.next() {
        match c {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok(c) if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            Ok(c) => out.push(c),
            Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    out.push('"');
}

/// `[code, category, start, length, message, related, file, unnecessary, deprecated]`, as the
/// runner writes TypeScript's.
fn diagnostic(program: &Program, d: &Diagnostic, out: &mut String) {
    let (start, length) = match d.file {
        Some(_) => (d.start.to_string(), d.length.to_string()),
        None => ("null".into(), "null".into()),
    };
    out.push_str(&format!("[{},{},{start},{length},", d.message.code, d.message.category));
    json_string(&flatten(&d.message), out);
    out.push_str(",[");
    for (i, related) in d.related.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        diagnostic(program, related, out);
    }
    out.push_str("],");
    match d.file.filter(|_| !d.detached) {
        Some(f) => json_string(&program.files[f].file_name.encode_utf16().collect::<Vec<_>>(), out),
        None => out.push_str("null"),
    }
    // The tags the editor fades or strikes a marker through for.
    out.push_str(&format!(",{},{}]", u8::from(d.reports_unnecessary), u8::from(d.reports_deprecated)));
}

/// The semantic or suggestion diagnostics of each root file.
fn diagnostics(program: &Program, roots: &[String], suggestions: bool) -> String {
    let mut out = String::from("[");
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            let mut checker = Checker::new(program);
            let list = if suggestions {
                checker.suggestion_diagnostics_of(file)
            } else {
                checker.semantic_diagnostics(file)
            };
            for (j, d) in list.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                diagnostic(program, d, &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

fn locations(program: &Program, roots: &[String]) -> String {
    let mut out = String::from("[");
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            for (j, line) in Checker::new(program).describe_locations(file).iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                json_string(&line.encode_utf16().collect::<Vec<_>>(), &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.expect("a manifest line");
        let parts: Vec<&str> = line.split('\t').collect();
        let [feature, option_list, roots, lib_directory] = parts[..] else { panic!("bad manifest line {line}") };
        let mut files = HashMap::new();
        let mut root_names = Vec::new();
        for root in roots.split('&').filter(|r| !r.is_empty()) {
            let (name, path) = root.split_once('=').expect("name=path");
            files.insert(name.to_string(), path.to_string());
            root_names.push(name.to_string());
        }
        let host = FileHost { files, lib_directory: lib_directory.to_string(), cache: RefCell::default() };
        let program = Program::new(&host, &root_names, options(option_list));
        let result = match feature {
            "files" => program.files.iter().map(|f| f.file_name.as_str()).collect::<Vec<_>>().join(" "),
            "globals" => globals(&Checker::new(&program)),
            "diagnostics" => diagnostics(&program, &root_names, false),
            "suggestions" => diagnostics(&program, &root_names, true),
            "locations" => locations(&program, &root_names),
            other => panic!("unknown feature {other}"),
        };
        writeln!(out, "{result}").expect("write");
        out.flush().expect("flush");
    }
}
