//! The language of a file from its path or its first line (`languagesAssociations.js`).

use serde_json::Value;

use crate::js_regex::Regex;
use crate::language_selector::glob_matches;
use crate::monarch::Registry;

/// What a language is recognised by.
enum Mark {
    /// Compared with the lower-cased name of a file, case-insensitively
    /// (`equals` of `strings.js` always ignores case).
    FileName(String),
    Extension(String),
    /// A `filenamePatterns` glob, matched case-insensitively against
    /// the whole path when it contains a separator, else the name.
    FilePattern(String),
    FirstLine(Regex),
}

/// The marks of all languages, in the order they were registered. The last one wins.
#[derive(Default)]
pub(crate) struct Associations {
    marks: Vec<(String, Mark)>,
}

impl Associations {
    /// The part of `_mergeLanguage` for the files of a language.
    pub(crate) fn register(&mut self, id: &str, entry: &Value) {
        let list = |key: &str| {
            let values = entry.get(key).and_then(Value::as_array);
            let texts = values.into_iter().flatten().filter_map(Value::as_str);
            texts.map(str::to_string).collect::<Vec<_>>()
        };
        for extension in list("extensions") {
            self.add(id, Mark::Extension(extension.to_lowercase()));
        }
        for name in list("filenames") {
            self.add(id, Mark::FileName(name.to_lowercase()));
        }
        for pattern in list("filenamePatterns") {
            self.add(id, Mark::FilePattern(pattern));
        }
        if let Some(pattern) = entry.get("firstLine").and_then(Value::as_str) {
            if !pattern.is_empty() {
                let anchored = if pattern.starts_with('^') {
                    pattern.to_string()
                } else {
                    format!("^{pattern}")
                };
                let units: Vec<u16> = anchored.encode_utf16().collect();
                if let Ok(regex) = Regex::new(&units, "") {
                    self.add(id, Mark::FirstLine(regex));
                }
            }
        }
    }

    fn add(&mut self, id: &str, mark: Mark) {
        self.marks.push((id.to_string(), mark));
    }

    /// `getAssociationByPath`: the exact name first, then the longest
    /// filename pattern, then the longest extension; within each, the
    /// last registered wins.
    fn by_path(&self, path: &str) -> Option<&str> {
        let path = path.to_lowercase();
        let name = path.trim_end_matches('/').rsplit('/').next()?;
        let mut pattern_match: Option<(&str, usize)> = None;
        let mut extension_match: Option<(&str, usize)> = None;
        for (id, mark) in self.marks.iter().rev() {
            match mark {
                Mark::FileName(n) if n == name => return Some(id),
                Mark::FilePattern(pattern)
                    if pattern_match.is_none_or(|(_, l)| pattern.len() > l) =>
                {
                    let target = if pattern.contains('/') { &path } else { name };
                    if glob_matches(&Value::String(pattern.clone()), target, true, true) {
                        pattern_match = Some((id, pattern.len()));
                    }
                }
                Mark::Extension(e)
                    if name.ends_with(e.as_str())
                        && extension_match.is_none_or(|(_, l)| e.len() > l) =>
                {
                    extension_match = Some((id, e.len()));
                }
                _ => {}
            }
        }
        pattern_match.or(extension_match).map(|(id, _)| id)
    }

    fn by_first_line(&self, line: &[u16]) -> Option<&str> {
        let line = line.strip_prefix(&[0xFEFF]).unwrap_or(line);
        let mut marks = self.marks.iter().rev();
        marks.find_map(|(id, mark)| match mark {
            Mark::FirstLine(regex) if !line.is_empty() && regex.test(line, 0) => Some(id.as_str()),
            _ => None,
        })
    }
}

impl Registry {
    /// `guessLanguageIdByFilepathOrFirstLine`: `None` for a file that no language claims. Monaco does not look at the
    /// first line of a text without a path.
    pub fn detect_language(&self, path: &str, first_line: &[u16]) -> Option<String> {
        if path.is_empty() {
            return None;
        }
        self.with_associations(|associations| {
            associations
                .by_path(path)
                .or_else(|| associations.by_first_line(first_line))
                .map(str::to_string)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::monarch::bundled_registry;

    #[test]
    fn finds_the_language_of_a_file() {
        let registry = bundled_registry();
        let detect = |path: &str, line: &str| {
            let units: Vec<u16> = line.encode_utf16().collect();
            registry.detect_language(path, &units)
        };
        let id = |s: &str| Some(s.to_string());
        assert_eq!(detect("/a/b.TS", ""), id("typescript"));
        assert_eq!(detect("/a/b.html.liquid", ""), id("liquid"));
        // Two languages claim `.pp`, and Ruby is registered last.
        assert_eq!(detect("/x.pp", ""), id("ruby"));
        assert_eq!(detect("/config", ""), id("ini"));
        assert_eq!(detect("/Dockerfile", ""), id("dockerfile"));
        assert_eq!(detect("/run", "#!/usr/bin/env node"), id("javascript"));
        assert_eq!(detect("/run", "\u{feff}<?xml version=\"1.0\"?>"), id("xml"));
        assert_eq!(detect("", "#!/usr/bin/env node"), None);
    }
}
