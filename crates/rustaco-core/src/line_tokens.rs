//! Monaco's `LineTokens` (`editor/common/tokens/lineTokens.js`): the encoded tokens of one line, as end offset
//! and metadata pairs. The renderer and the colorizer read a line through this.

use crate::token_theme::{
    class_name_from_metadata, inline_style_from_metadata, Color, BALANCED_BRACKETS_MASK,
    DEFAULT_METADATA,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineTokens {
    /// End offset and metadata, alternating. The last end offset is the line's length.
    tokens: Vec<u32>,
    text_len: usize,
}

impl LineTokens {
    /// From the start offset and metadata pairs a tokenizer answers, converted to end offsets as
    /// `LineTokens.convertToEndOffset` does.
    pub fn from_start_offsets(mut tokens: Vec<u32>, text_len: usize) -> LineTokens {
        let count = tokens.len() / 2;
        if count > 0 {
            for i in 0..count - 1 {
                tokens[i * 2] = tokens[(i + 1) * 2];
            }
            tokens[(count - 1) * 2] = text_len as u32;
        }
        LineTokens { tokens, text_len }
    }

    /// From end offset and metadata pairs, as the model store keeps them.
    pub fn from_end_offsets(tokens: Vec<u32>, text_len: usize) -> LineTokens {
        LineTokens { tokens, text_len }
    }

    /// `LineTokens.createEmpty`.
    pub fn create_empty(text_len: usize) -> LineTokens {
        LineTokens {
            tokens: vec![text_len as u32, DEFAULT_METADATA],
            text_len,
        }
    }

    /// The tokens of a line with none of its own (`getDefaultMetadata` of the model store): the default
    /// colours, the model's language, and brackets guessed at.
    pub fn default_for_language(text_len: usize, language_id: u32) -> LineTokens {
        LineTokens {
            tokens: vec![
                text_len as u32,
                language_id | DEFAULT_METADATA | BALANCED_BRACKETS_MASK,
            ],
            text_len,
        }
    }

    /// The raw end offset and metadata pairs.
    pub fn raw(&self) -> &[u32] {
        &self.tokens
    }

    pub fn text_len(&self) -> usize {
        self.text_len
    }

    /// `getCount`.
    pub fn count(&self) -> usize {
        self.tokens.len() / 2
    }

    /// `getStartOffset`.
    pub fn start_offset(&self, index: usize) -> usize {
        if index > 0 {
            self.tokens[(index - 1) * 2] as usize
        } else {
            0
        }
    }

    /// `getEndOffset`.
    pub fn end_offset(&self, index: usize) -> usize {
        self.tokens[index * 2] as usize
    }

    /// `getMetadata`.
    pub fn metadata(&self, index: usize) -> u32 {
        self.tokens[index * 2 + 1]
    }

    /// `getClassName`.
    pub fn class_name(&self, index: usize) -> String {
        class_name_from_metadata(self.metadata(index))
    }

    /// `getInlineStyle`.
    pub fn inline_style(&self, index: usize, color_map: &[Option<Color>]) -> String {
        inline_style_from_metadata(self.metadata(index), color_map)
    }

    /// `findTokenIndexAtOffset`.
    pub fn find_index_at_offset(&self, offset: usize) -> usize {
        find_index_in_tokens_array(&self.tokens, offset)
    }
}

/// `LineTokens.findIndexInTokensArray`, over end offset and metadata pairs.
pub fn find_index_in_tokens_array(tokens: &[u32], desired_index: usize) -> usize {
    if tokens.len() <= 2 {
        return 0;
    }
    let mut low = 0usize;
    let mut high = tokens.len() / 2 - 1;
    while low < high {
        let mid = low + (high - low) / 2;
        let end_offset = tokens[mid * 2] as usize;
        if end_offset == desired_index {
            return mid + 1;
        } else if end_offset < desired_index {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_offsets_become_end_offsets() {
        let tokens = LineTokens::from_start_offsets(vec![0, 10, 3, 20, 5, 30], 8);
        assert_eq!(tokens.raw(), &[3, 10, 5, 20, 8, 30]);
        assert_eq!(tokens.count(), 3);
        assert_eq!(tokens.start_offset(2), 5);
        assert_eq!(tokens.end_offset(0), 3);
        assert_eq!(tokens.find_index_at_offset(3), 1);
        assert_eq!(tokens.find_index_at_offset(4), 1);
        assert_eq!(tokens.find_index_at_offset(8), 2);
    }
}
