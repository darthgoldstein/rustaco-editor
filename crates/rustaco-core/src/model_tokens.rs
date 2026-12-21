//! Monaco's `TextModelTokens` for the classic token output: the tokens of each line, and the state at the end of
//! each line, for the valid prefix of the model. An edit drops the lines from its first changed line on, and the
//! next request tokenizes them again from the state before them, as Monaco's lazy tokenization does.

use crate::model::TextModel;
use crate::monarch::{LineState, MonarchError, Registry, Token};

/// The language of a model, and its cached line tokens.
#[derive(Clone, Debug)]
pub(crate) struct ModelTokens {
    /// Monaco's `getLanguageId()`. A model's default language is `plaintext`.
    pub(crate) language_id: String,
    /// For each line from the first, its tokens and the state at its end.
    lines: Vec<(Vec<Token>, LineState)>,
}

impl Default for ModelTokens {
    fn default() -> Self {
        ModelTokens {
            language_id: "plaintext".to_string(),
            lines: Vec::new(),
        }
    }
}

impl ModelTokens {
    /// Drops the cached lines from the 0-based `line` on.
    pub(crate) fn invalidate_from(&mut self, line: usize) {
        self.lines.truncate(line);
    }
}

impl TextModel {
    /// Monaco's `getLanguageId()`.
    pub fn language_id(&self) -> &str {
        &self.tokens.language_id
    }

    /// Monaco's `setLanguage`: the previous language when it changed, and the tokens are dropped.
    pub fn set_language_id(&mut self, language_id: &str) -> Option<String> {
        if self.tokens.language_id == language_id {
            return None;
        }
        self.tokens.invalidate_from(0);
        Some(std::mem::replace(
            &mut self.tokens.language_id,
            language_id.to_string(),
        ))
    }

    /// The classic tokens of a line (1-based), tokenizing the lines before it as needed.
    pub fn line_tokens(&mut self, reg: &Registry, line: usize) -> Result<Vec<Token>, MonarchError> {
        if line == 0 || line > self.line_count() {
            return Err(MonarchError::Definition(format!(
                "line {line} is out of range"
            )));
        }
        let target = line - 1;
        while self.tokens.lines.len() <= target {
            let idx = self.tokens.lines.len();
            let state = match self.tokens.lines.last() {
                Some((_, end)) => end.clone(),
                None => reg.initial_state_for(&self.tokens.language_id)?,
            };
            let text = self.line_content_units(idx + 1).unwrap_or_default();
            // Monaco passes `hasEOL` as false for the last line only.
            let has_eol = idx + 1 < self.line_count();
            // Monaco's `safeTokenize`: a tokenizer that throws logs the error, and the line gets one token of the
            // model's language with its start state carried through.
            let (tokens, end) =
                match reg.tokenize_line(&self.tokens.language_id, &text, has_eol, &state) {
                    Ok(result) => result,
                    Err(_) => (
                        vec![Token {
                            offset: 0,
                            token_type: String::new(),
                            language: self.tokens.language_id.clone(),
                        }],
                        state.clone(),
                    ),
                };
            self.tokens.lines.push((tokens, end));
        }
        Ok(self.tokens.lines[target].0.clone())
    }
}
