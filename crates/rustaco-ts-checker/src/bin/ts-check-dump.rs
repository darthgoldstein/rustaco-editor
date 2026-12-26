//! Runs the checker over the cases of `tests/conformance/ts-check-run.cjs`: one line of standard
//! input per case, `feature\toptions\troots\tlibDirectory`, and one line of output.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};

use rustaco_ts_checker::checker::Checker;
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
            "noImplicitOverride" => o.no_implicit_override = flag,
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
            other => panic!("unknown feature {other}"),
        };
        writeln!(out, "{result}").expect("write");
        out.flush().expect("flush");
    }
}
