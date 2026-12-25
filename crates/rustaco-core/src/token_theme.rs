//! Themes: `TokenTheme` and the colour map (`editor/common/languages/supports/tokenization.js`), the encoded
//! token metadata (`editor/common/encodedTokenAttributes.js`), the built-in themes
//! (`editor/standalone/common/themes.js`, in `data/themes.json`) and the standalone theme service
//! (`editor/standalone/browser/standaloneThemeService.js`).
//!
//! A token's metadata is Monaco's 32-bit word: language id, standard token type, balanced-brackets bit, font
//! style, foreground and background colour ids. Neighbouring tokens of equal metadata are joined by the
//! encoded collector, and the bracket tokenizer reads joined tokens as one text, so the current theme is kept
//! here for the parts of the core that only compare metadata. The theme service itself is owned by the host
//! (the wasm layer), which tells this module when the current token theme changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

// ---------------------------------------------------------------------------------------------------------------
// Colour (`base/common/color.js`, the parts themes use)
// ---------------------------------------------------------------------------------------------------------------

/// Monaco's `Color`: an RGBA colour. Alpha is kept as Monaco keeps it, rounded to three decimals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f64,
}

fn round_float(number: f64, decimal_points: u32) -> f64 {
    let decimal = 10f64.powi(decimal_points as i32);
    (number * decimal).round() / decimal
}

impl Color {
    pub fn new(r: i64, g: i64, b: i64, a: f64) -> Color {
        Color {
            r: r.clamp(0, 255) as u8,
            g: g.clamp(0, 255) as u8,
            b: b.clamp(0, 255) as u8,
            a: round_float(a.clamp(0.0, 1.0), 3),
        }
    }

    /// `Color.fromHex`: `#RGB`, `#RGBA`, `#RRGGBB` and `#RRGGBBAA`; anything else is red.
    pub fn from_hex(hex: &str) -> Color {
        parse_hex(hex).unwrap_or(Color::new(255, 0, 0, 1.0))
    }

    pub fn is_opaque(&self) -> bool {
        self.a == 1.0
    }

    /// `Color.toString`: `#rrggbb` when opaque, else `rgba(r, g, b, a)` with two decimals.
    pub fn css(&self) -> String {
        if self.is_opaque() {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            // `+(a).toFixed(2)` in JavaScript: two decimals, then the shortest form of that number.
            let a = format!("{:.2}", self.a);
            let a = a.trim_end_matches('0').trim_end_matches('.');
            format!("rgba({}, {}, {}, {})", self.r, self.g, self.b, a)
        }
    }
}

/// `_parseHexDigit`: a digit that is not hexadecimal counts as 0, as the arithmetic in Monaco makes it.
fn hex_digit(c: u8) -> i64 {
    match c {
        b'0'..=b'9' => i64::from(c - b'0'),
        b'a'..=b'f' => i64::from(c - b'a') + 10,
        b'A'..=b'F' => i64::from(c - b'A') + 10,
        _ => 0,
    }
}

/// `Color.Format.CSS.parseHex`.
fn parse_hex(hex: &str) -> Option<Color> {
    let bytes = hex.as_bytes();
    if bytes.first() != Some(&b'#') {
        return None;
    }
    let pair = |i: usize| 16 * hex_digit(bytes[i]) + hex_digit(bytes[i + 1]);
    match bytes.len() {
        7 => Some(Color::new(pair(1), pair(3), pair(5), 1.0)),
        9 => Some(Color::new(pair(1), pair(3), pair(5), pair(7) as f64 / 255.0)),
        4 => {
            let (r, g, b) = (hex_digit(bytes[1]), hex_digit(bytes[2]), hex_digit(bytes[3]));
            Some(Color::new(16 * r + r, 16 * g + g, 16 * b + b, 1.0))
        }
        5 => {
            let (r, g, b, a) = (
                hex_digit(bytes[1]),
                hex_digit(bytes[2]),
                hex_digit(bytes[3]),
                hex_digit(bytes[4]),
            );
            Some(Color::new(
                16 * r + r,
                16 * g + g,
                16 * b + b,
                (16 * a + a) as f64 / 255.0,
            ))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Encoded metadata (`encodedTokenAttributes.js`)
// ---------------------------------------------------------------------------------------------------------------

/// `MetadataConsts.BALANCED_BRACKETS_MASK`, set by the encoded collector on every token it emits.
pub const BALANCED_BRACKETS_MASK: u32 = 1 << 10;

/// `StandardTokenType`: `Other`, `Comment`, `String`, `RegEx`.
pub(crate) const STD_OTHER: u8 = 0;
pub(crate) const STD_COMMENT: u8 = 1;
pub(crate) const STD_STRING: u8 = 2;
pub(crate) const STD_REGEX: u8 = 3;

/// Monaco's `toStandardTokenType`: the first of `comment`, `string`, `regex` or `regexp` that is a whole word of
/// the token type, with `\b` word boundaries on `\w` characters.
pub(crate) fn standard_token_type(token_type: &str) -> u8 {
    for word in token_type.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        match word {
            "comment" => return STD_COMMENT,
            "string" => return STD_STRING,
            "regex" | "regexp" => return STD_REGEX,
            _ => {}
        }
    }
    STD_OTHER
}

/// `TokenMetadata.getLanguageId`.
pub fn metadata_language_id(metadata: u32) -> u32 {
    metadata & 0xff
}

/// `TokenMetadata.getTokenType`.
pub(crate) fn metadata_standard_type(metadata: u32) -> u8 {
    ((metadata >> 8) & 0x3) as u8
}

/// `TokenMetadata.getFontStyle`: italic 1, bold 2, underline 4, strikethrough 8.
pub fn metadata_font_style(metadata: u32) -> u32 {
    (metadata >> 11) & 0xf
}

/// `TokenMetadata.getForeground`.
pub fn metadata_foreground(metadata: u32) -> u32 {
    (metadata >> 15) & 0x1ff
}

/// `TokenMetadata.getBackground`.
pub fn metadata_background(metadata: u32) -> u32 {
    metadata >> 24
}

/// `TokenMetadata.getClassNameFromMetadata`.
pub fn class_name_from_metadata(metadata: u32) -> String {
    let mut class_name = format!("mtk{}", metadata_foreground(metadata));
    let font_style = metadata_font_style(metadata);
    if font_style & 1 != 0 {
        class_name.push_str(" mtki");
    }
    if font_style & 2 != 0 {
        class_name.push_str(" mtkb");
    }
    if font_style & 4 != 0 {
        class_name.push_str(" mtku");
    }
    if font_style & 8 != 0 {
        class_name.push_str(" mtks");
    }
    class_name
}

/// `TokenMetadata.getInlineStyleFromMetadata`. A colour id with no colour reads as `undefined`, as in Monaco.
pub fn inline_style_from_metadata(metadata: u32, color_map: &[Option<Color>]) -> String {
    let foreground = metadata_foreground(metadata) as usize;
    let color = color_map
        .get(foreground)
        .copied()
        .flatten()
        .map_or_else(|| "undefined".to_string(), |c| c.css());
    let mut result = format!("color: {color};");
    let font_style = metadata_font_style(metadata);
    if font_style & 1 != 0 {
        result.push_str("font-style: italic;");
    }
    if font_style & 2 != 0 {
        result.push_str("font-weight: bold;");
    }
    let mut text_decoration = String::new();
    if font_style & 4 != 0 {
        text_decoration.push_str(" underline");
    }
    if font_style & 8 != 0 {
        text_decoration.push_str(" line-through");
    }
    if !text_decoration.is_empty() {
        result.push_str(&format!("text-decoration:{text_decoration};"));
    }
    result
}

/// `LineTokens.defaultTokenMetadata`, and the metadata of `nullTokenizeEncoded` without its language.
pub const DEFAULT_METADATA: u32 = (1 << 15) | (2 << 24);

// ---------------------------------------------------------------------------------------------------------------
// Token theme rules (`languages/supports/tokenization.js`)
// ---------------------------------------------------------------------------------------------------------------

/// One rule of a theme, Monaco's `ITokenThemeRule`. A field that is not a string in the theme data is absent.
#[derive(Clone, Debug, Default)]
pub struct TokenThemeRule {
    pub token: String,
    pub foreground: Option<String>,
    pub background: Option<String>,
    pub font_style: Option<String>,
}

impl TokenThemeRule {
    pub fn new(token: &str) -> TokenThemeRule {
        TokenThemeRule {
            token: token.to_string(),
            ..Default::default()
        }
    }
}

/// A parsed rule: font style -1 when not set, else the `FontStyle` bits.
struct ParsedRule {
    token: String,
    index: usize,
    font_style: i32,
    foreground: Option<String>,
    background: Option<String>,
}

/// `parseTokenTheme`.
fn parse_token_theme(source: &[TokenThemeRule]) -> Vec<ParsedRule> {
    source
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let mut font_style = -1;
            if let Some(style) = &entry.font_style {
                font_style = 0;
                for segment in style.split(' ') {
                    match segment {
                        "italic" => font_style |= 1,
                        "bold" => font_style |= 2,
                        "underline" => font_style |= 4,
                        "strikethrough" => font_style |= 8,
                        _ => {}
                    }
                }
            }
            ParsedRule {
                token: entry.token.clone(),
                index,
                font_style,
                foreground: entry.foreground.clone(),
                background: entry.background.clone(),
            }
        })
        .collect()
}

/// `ColorMap`: colour ids from 1, in the order colours are first met. Id 0 is no colour.
#[derive(Default)]
struct ColorMap {
    last_id: u32,
    id_to_color: Vec<Option<Color>>,
    color_to_id: HashMap<String, u32>,
}

impl ColorMap {
    fn get_id(&mut self, color: Option<&str>) -> Result<u32, String> {
        let Some(color) = color else {
            return Ok(0);
        };
        // `/^#?([0-9A-Fa-f]{6})([0-9A-Fa-f]{2})?$/`: the alpha part, when present, is dropped.
        let hex = color.strip_prefix('#').unwrap_or(color);
        let valid = (hex.len() == 6 || hex.len() == 8)
            && hex.bytes().all(|c| c.is_ascii_hexdigit());
        if !valid {
            return Err(format!("Illegal value for token color: {color}"));
        }
        let color = hex[..6].to_uppercase();
        if let Some(&id) = self.color_to_id.get(&color) {
            return Ok(id);
        }
        self.last_id += 1;
        let id = self.last_id;
        self.color_to_id.insert(color.clone(), id);
        if self.id_to_color.len() <= id as usize {
            self.id_to_color.resize(id as usize + 1, None);
        }
        self.id_to_color[id as usize] = Some(Color::from_hex(&format!("#{color}")));
        Ok(id)
    }
}

/// `ThemeTrieElementRule`.
#[derive(Clone, Copy)]
struct TrieRule {
    font_style: i32,
    foreground: u32,
    background: u32,
}

impl TrieRule {
    fn metadata(&self) -> u32 {
        ((self.font_style as u32) << 11) | (self.foreground << 15) | (self.background << 24)
    }

    fn accept_overwrite(&mut self, font_style: i32, foreground: u32, background: u32) {
        if font_style != -1 {
            self.font_style = font_style;
        }
        if foreground != 0 {
            self.foreground = foreground;
        }
        if background != 0 {
            self.background = background;
        }
    }
}

/// `ThemeTrieElement`: one node per dotted segment of a token type.
#[derive(Clone)]
struct Trie {
    main_rule: TrieRule,
    children: HashMap<String, Trie>,
}

impl Trie {
    fn new(main_rule: TrieRule) -> Trie {
        Trie {
            main_rule,
            children: HashMap::new(),
        }
    }

    fn match_rule(&self, token: &str) -> TrieRule {
        if token.is_empty() {
            return self.main_rule;
        }
        let (head, tail) = match token.find('.') {
            Some(dot) => (&token[..dot], &token[dot + 1..]),
            None => (token, ""),
        };
        match self.children.get(head) {
            Some(child) => child.match_rule(tail),
            None => self.main_rule,
        }
    }

    fn insert(&mut self, token: &str, font_style: i32, foreground: u32, background: u32) {
        if token.is_empty() {
            self.main_rule
                .accept_overwrite(font_style, foreground, background);
            return;
        }
        let (head, tail) = match token.find('.') {
            Some(dot) => (&token[..dot], &token[dot + 1..]),
            None => (token, ""),
        };
        let main_rule = self.main_rule;
        let child = self
            .children
            .entry(head.to_string())
            .or_insert_with(|| Trie::new(main_rule));
        child.insert(tail, font_style, foreground, background);
    }
}

/// Monaco's `TokenTheme`: the rules of a theme resolved into a trie, with its colour map.
pub struct TokenTheme {
    /// Which theme this is, for caches of encoded tokens: two themes may give one token type different metadata,
    /// and a theme's metadata never changes once it is made.
    id: u64,
    color_map: Vec<Option<Color>>,
    root: Trie,
    /// Metadata without the language bits, by token type.
    cache: RefCell<HashMap<String, u32>>,
}

impl TokenTheme {
    /// `TokenTheme.createFromRawTokenTheme`. `custom_token_colors` is the theme's `encodedTokensColors`.
    pub fn create(
        source: &[TokenThemeRule],
        custom_token_colors: &[String],
    ) -> Result<TokenTheme, String> {
        // `resolveParsedTokenThemeRules`.
        let mut parsed = parse_token_theme(source);
        parsed.sort_by(|a, b| a.token.cmp(&b.token).then(a.index.cmp(&b.index)));
        let mut default_font_style = 0;
        let mut default_foreground = "000000".to_string();
        let mut default_background = "ffffff".to_string();
        while parsed.first().is_some_and(|rule| rule.token.is_empty()) {
            let incoming = parsed.remove(0);
            if incoming.font_style != -1 {
                default_font_style = incoming.font_style;
            }
            if let Some(foreground) = incoming.foreground {
                default_foreground = foreground;
            }
            if let Some(background) = incoming.background {
                default_background = background;
            }
        }
        let mut color_map = ColorMap::default();
        for color in custom_token_colors {
            color_map.get_id(Some(color))?;
        }
        let foreground_id = color_map.get_id(Some(&default_foreground))?;
        let background_id = color_map.get_id(Some(&default_background))?;
        let mut root = Trie::new(TrieRule {
            font_style: default_font_style,
            foreground: foreground_id,
            background: background_id,
        });
        for rule in &parsed {
            let foreground = color_map.get_id(rule.foreground.as_deref())?;
            let background = color_map.get_id(rule.background.as_deref())?;
            root.insert(&rule.token, rule.font_style, foreground, background);
        }
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Ok(TokenTheme {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            color_map: color_map.id_to_color,
            root,
            cache: RefCell::new(HashMap::new()),
        })
    }

    /// Which theme this is, for caches keyed by theme.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// `getColorMap`: the colours by id, with no colour at 0.
    pub fn color_map(&self) -> &[Option<Color>] {
        &self.color_map
    }

    /// `TokenTheme._match`: the metadata of a token type, without standard type or language.
    pub fn match_metadata(&self, token: &str) -> u32 {
        self.root.match_rule(token).metadata()
    }

    /// `TokenTheme.match(languageId, token)`.
    pub fn match_token(&self, language_id: u32, token: &str) -> u32 {
        let cached = self.cache.borrow().get(token).copied();
        let result = match cached {
            Some(result) => result,
            None => {
                let result = self.match_metadata(token)
                    | (u32::from(standard_token_type(token)) << 8);
                self.cache.borrow_mut().insert(token.to_string(), result);
                result
            }
        };
        result | language_id
    }
}

/// `generateTokensCSSForColorMap`.
pub fn generate_tokens_css(color_map: &[Option<Color>]) -> String {
    let mut rules: Vec<String> = Vec::new();
    for (i, color) in color_map.iter().enumerate().skip(1) {
        let color = color.map_or_else(|| "undefined".to_string(), |c| c.css());
        rules.push(format!(".mtk{i} {{ color: {color}; }}"));
    }
    rules.push(".mtki { font-style: italic; }".to_string());
    rules.push(".mtkb { font-weight: bold; }".to_string());
    rules.push(".mtku { text-decoration: underline; text-underline-position: under; }".to_string());
    rules.push(".mtks { text-decoration: line-through; }".to_string());
    rules.push(
        ".mtks.mtku { text-decoration: underline line-through; text-underline-position: under; }"
            .to_string(),
    );
    rules.join("\n")
}

// ---------------------------------------------------------------------------------------------------------------
// Standalone themes (`standaloneThemeService.js`, `themes.js`)
// ---------------------------------------------------------------------------------------------------------------

/// Monaco's `IStandaloneThemeData`. `rules` and `colors` are absent when the theme data has none, which Monaco
/// only notices when the token theme is read.
#[derive(Clone, Debug, Default)]
pub struct ThemeData {
    pub base: String,
    pub inherit: bool,
    pub rules: Option<Vec<TokenThemeRule>>,
    pub encoded_tokens_colors: Option<Vec<String>>,
    /// Colour id to value, in the order the theme data lists them.
    pub colors: Option<Vec<(String, String)>>,
}

/// The built-in themes in registration order, as `getBuiltinRules` answers them. The service keeps its own
/// copy, because Monaco's token-theme computation writes into a base theme's rules (see `token_theme`).
fn builtin_themes() -> Vec<(String, ThemeData)> {
    let entries: serde_json::Value =
        serde_json::from_str(include_str!("../data/themes.json")).expect("themes.json parses");
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::to_string)
    };
    entries
        .as_array()
        .expect("themes.json is a list")
        .iter()
        .map(|entry| {
            let rules = entry["rules"]
                .as_array()
                .expect("a built-in theme has rules")
                .iter()
                .map(|rule| TokenThemeRule {
                    token: text(rule, "token").unwrap_or_default(),
                    foreground: text(rule, "foreground"),
                    background: text(rule, "background"),
                    font_style: text(rule, "fontStyle"),
                })
                .collect();
            let colors = entry["colors"]
                .as_array()
                .expect("a built-in theme has colours")
                .iter()
                .map(|pair| {
                    (
                        pair[0].as_str().expect("a colour id").to_string(),
                        pair[1].as_str().expect("a colour value").to_string(),
                    )
                })
                .collect();
            (
                text(entry, "name").expect("a built-in theme has a name"),
                ThemeData {
                    base: text(entry, "base").expect("a built-in theme has a base"),
                    inherit: entry["inherit"].as_bool().unwrap_or(false),
                    rules: Some(rules),
                    encoded_tokens_colors: None,
                    colors: Some(colors),
                },
            )
        })
        .collect()
}

pub fn is_builtin_theme(name: &str) -> bool {
    matches!(name, "vs" | "vs-dark" | "hc-black" | "hc-light")
}

/// Monaco's `StandaloneTheme`.
pub struct StandaloneTheme {
    /// `themeName`.
    pub name: String,
    /// `id`: the name for a built-in theme, else `base + ' ' + name`.
    pub id: String,
    data: ThemeData,
    token_theme: RefCell<Option<Rc<TokenTheme>>>,
    colors: RefCell<Option<Vec<(String, Color)>>>,
}

impl StandaloneTheme {
    fn new(name: &str, data: ThemeData) -> StandaloneTheme {
        let (id, theme_name) = if name.is_empty() {
            (data.base.clone(), data.base.clone())
        } else if is_builtin_theme(name) {
            (name.to_string(), name.to_string())
        } else {
            (format!("{} {}", data.base, name), name.to_string())
        };
        StandaloneTheme {
            name: theme_name,
            id,
            data,
            token_theme: RefCell::new(None),
            colors: RefCell::new(None),
        }
    }

    pub fn base(&self) -> &str {
        &self.data.base
    }

    /// `type`: Monaco's `ColorScheme` for the base.
    pub fn scheme(&self) -> &'static str {
        match self.data.base.as_str() {
            "vs" => "light",
            "hc-black" => "hcDark",
            "hc-light" => "hcLight",
            _ => "dark",
        }
    }

    /// `notifyBaseUpdated`.
    fn notify_base_updated(&self) {
        if self.data.inherit {
            *self.colors.borrow_mut() = None;
            *self.token_theme.borrow_mut() = None;
        }
    }

    /// `getColors`: the theme's colours, with the base theme's where it inherits and has none of its own.
    pub fn colors(&self, builtin: &[(String, ThemeData)]) -> Vec<(String, Color)> {
        if let Some(colors) = self.colors.borrow().as_ref() {
            return colors.clone();
        }
        let mut colors: Vec<(String, Color)> = Vec::new();
        if let Some(own) = &self.data.colors {
            for (id, value) in own {
                colors.push((id.clone(), Color::from_hex(value)));
            }
        }
        if self.data.inherit {
            if let Some((_, base)) = builtin.iter().find(|(name, _)| *name == self.data.base) {
                if let Some(base_colors) = &base.colors {
                    for (id, value) in base_colors {
                        if !colors.iter().any(|(name, _)| name == id) {
                            colors.push((id.clone(), Color::from_hex(value)));
                        }
                    }
                }
            }
        }
        // The `symbolIcons` contribution's registered colours: the one
        // part of the colour registry's defaults that is ported, so a
        // theme that does not define them still colours symbol icons
        // as Monaco does. The rest of the registry stays a recorded
        // gap (section 7, milestone 5).
        let foreground = colors
            .iter()
            .find(|(name, _)| name == "foreground")
            .map(|(_, color)| color.css());
        for (id, value) in
            crate::contrib2::symbol_icon_colors(self.scheme(), foreground.as_deref())
        {
            if !colors.iter().any(|(name, _)| *name == id) {
                colors.push((id, Color::from_hex(&value)));
            }
        }
        *self.colors.borrow_mut() = Some(colors.clone());
        colors
    }

    /// `getColor` without the colour registry's defaults, which are not ported yet: a colour the theme does
    /// not define is absent here, where Monaco answers the registered default.
    pub fn color(&self, builtin: &[(String, ThemeData)], id: &str) -> Option<Color> {
        self.colors(builtin)
            .into_iter()
            .find(|(name, _)| name == id)
            .map(|(_, color)| color)
    }

    /// `tokenTheme`, computed on first read. Monaco writes the `editor.foreground`/`editor.background` rule
    /// into the base theme's rule list when the theme inherits, so later computations see it too; `builtin` is
    /// the service's copy of the built-in data, and is written to the same way.
    pub fn token_theme(
        &self,
        builtin: &mut [(String, ThemeData)],
    ) -> Result<Rc<TokenTheme>, String> {
        if let Some(theme) = self.token_theme.borrow().as_ref() {
            return Ok(theme.clone());
        }
        let mut rules: Vec<TokenThemeRule> = Vec::new();
        let mut encoded: Vec<String> = Vec::new();
        if self.data.inherit {
            if let Some((_, base)) = builtin.iter().find(|(name, _)| *name == self.data.base) {
                rules = base.rules.clone().unwrap_or_default();
                if let Some(colors) = &base.encoded_tokens_colors {
                    encoded = colors.clone();
                }
            }
        }
        // Monaco reads `themeData.colors['editor.foreground']`, which throws when there are no colours.
        let Some(colors) = &self.data.colors else {
            return Err("Cannot read properties of undefined (reading 'editor.foreground')"
                .to_string());
        };
        let editor_foreground = colors
            .iter()
            .find(|(id, _)| id == "editor.foreground")
            .map(|(_, value)| value.clone());
        let editor_background = colors
            .iter()
            .find(|(id, _)| id == "editor.background")
            .map(|(_, value)| value.clone());
        if editor_foreground.is_some() || editor_background.is_some() {
            let rule = TokenThemeRule {
                token: String::new(),
                foreground: editor_foreground,
                background: editor_background,
                font_style: None,
            };
            if self.data.inherit {
                if let Some((_, base)) =
                    builtin.iter_mut().find(|(name, _)| *name == self.data.base)
                {
                    base.rules.get_or_insert_with(Vec::new).push(rule.clone());
                }
            }
            rules.push(rule);
        }
        // `rules.concat(this.themeData.rules)`: absent rules append an `undefined` entry, which the parser
        // then throws on.
        let Some(own_rules) = &self.data.rules else {
            return Err("Cannot read properties of undefined (reading 'fontStyle')".to_string());
        };
        rules.extend(own_rules.iter().cloned());
        if let Some(colors) = &self.data.encoded_tokens_colors {
            encoded = colors.clone();
        }
        let theme = Rc::new(TokenTheme::create(&rules, &encoded)?);
        *self.token_theme.borrow_mut() = Some(theme.clone());
        Ok(theme)
    }
}

/// Monaco's `StandaloneThemeService`, without the DOM: the host applies the CSS and tells the models.
pub struct ThemeService {
    builtin: Vec<(String, ThemeData)>,
    known: Vec<(String, Rc<StandaloneTheme>)>,
    current: Rc<StandaloneTheme>,
    auto_detect_high_contrast: bool,
    /// `languages.setColorMap`: replaces the theme's colour map for
    /// the token CSS until cleared.
    color_map_override: Option<Vec<Option<Color>>>,
}

impl Default for ThemeService {
    fn default() -> Self {
        Self::new()
    }
}

impl ThemeService {
    pub fn new() -> ThemeService {
        let builtin = builtin_themes();
        let known: Vec<(String, Rc<StandaloneTheme>)> = builtin
            .iter()
            .map(|(name, data)| {
                (
                    name.clone(),
                    Rc::new(StandaloneTheme::new(name, data.clone())),
                )
            })
            .collect();
        let current = known[0].1.clone();
        ThemeService {
            builtin,
            known,
            current,
            auto_detect_high_contrast: true,
            color_map_override: None,
        }
    }

    pub fn current(&self) -> &Rc<StandaloneTheme> {
        &self.current
    }

    pub fn builtin(&self) -> &[(String, ThemeData)] {
        &self.builtin
    }

    /// The current theme's token theme.
    pub fn current_token_theme(&mut self) -> Result<Rc<TokenTheme>, String> {
        let current = self.current.clone();
        current.token_theme(&mut self.builtin)
    }

    fn known_theme(&self, name: &str) -> Option<Rc<StandaloneTheme>> {
        self.known
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, theme)| theme.clone())
    }

    /// `defineTheme`. Returns whether the current theme changed, which is when the defined theme is the
    /// current one and Monaco refreshes it.
    pub fn define_theme(&mut self, name: &str, data: ThemeData) -> Result<bool, String> {
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err("Illegal theme name!".to_string());
        }
        if !is_builtin_theme(&data.base) && !is_builtin_theme(name) {
            return Err("Illegal theme base!".to_string());
        }
        let theme = Rc::new(StandaloneTheme::new(name, data));
        match self.known.iter_mut().find(|(known, _)| known == name) {
            Some(slot) => slot.1 = theme,
            None => self.known.push((name.to_string(), theme)),
        }
        if is_builtin_theme(name) {
            for (_, theme) in &self.known {
                if theme.base() == name {
                    theme.notify_base_updated();
                }
            }
        }
        if self.current.name == name {
            return Ok(self.set_theme(name));
        }
        Ok(false)
    }

    /// `setTheme`: an unknown name is the `vs` theme. Returns whether the theme changed; setting the theme
    /// that is already current does nothing.
    pub fn set_theme(&mut self, name: &str) -> bool {
        let theme = self
            .known_theme(name)
            .unwrap_or_else(|| self.known_theme("vs").expect("the vs theme is known"));
        self.update_actual_theme(theme)
    }

    fn update_actual_theme(&mut self, theme: Rc<StandaloneTheme>) -> bool {
        if Rc::ptr_eq(&self.current, &theme) {
            return false;
        }
        self.current = theme;
        true
    }

    /// `_onOSSchemeChanged`, with what the host read from `(forced-colors: active)`.
    pub fn os_scheme_changed(&mut self, wants_high_contrast: bool) -> bool {
        if !self.auto_detect_high_contrast {
            return false;
        }
        let scheme = self.current.scheme();
        let is_high_contrast = matches!(scheme, "hcDark" | "hcLight");
        if wants_high_contrast == is_high_contrast {
            return false;
        }
        let is_dark = matches!(scheme, "dark" | "hcDark");
        let name = match (is_dark, wants_high_contrast) {
            (true, true) => "hc-black",
            (true, false) => "vs-dark",
            (false, true) => "hc-light",
            (false, false) => "vs",
        };
        match self.known_theme(name) {
            Some(theme) => self.update_actual_theme(theme),
            None => false,
        }
    }

    /// `languages.setColorMap`: the given colours by id (index 0 is
    /// ignored, as Monaco's is), or `None` to go back to the theme's.
    pub fn set_color_map(&mut self, color_map: Option<Vec<String>>) {
        self.color_map_override = color_map.map(|colors| {
            let mut map: Vec<Option<Color>> = vec![None];
            for color in colors.iter().skip(1) {
                map.push(Some(Color::from_hex(color)));
            }
            map
        });
    }

    /// The colour map the token CSS is generated from: the override
    /// when one is set, else the current theme's.
    pub fn effective_color_map(&mut self) -> Result<Vec<Option<Color>>, String> {
        if let Some(map) = &self.color_map_override {
            return Ok(map.clone());
        }
        Ok(self.current_token_theme()?.color_map().to_vec())
    }

    /// `setAutoDetectHighContrast`.
    pub fn set_auto_detect_high_contrast(
        &mut self,
        auto_detect: bool,
        wants_high_contrast: bool,
    ) -> bool {
        self.auto_detect_high_contrast = auto_detect;
        self.os_scheme_changed(wants_high_contrast)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The current token theme, for the core's metadata comparisons
// ---------------------------------------------------------------------------------------------------------------

thread_local! {
    static CURRENT: RefCell<Option<Rc<TokenTheme>>> = const { RefCell::new(None) };
}

/// Tells the core which token theme is current. The host calls this when the theme changes, before the models
/// are tokenized again.
pub fn set_current_token_theme(theme: Rc<TokenTheme>) {
    CURRENT.with(|current| *current.borrow_mut() = Some(theme));
}

/// The current token theme, the `vs` theme until the host sets one.
pub fn current_token_theme() -> Rc<TokenTheme> {
    CURRENT.with(|current| {
        if let Some(theme) = current.borrow().as_ref() {
            return theme.clone();
        }
        let mut service = ThemeService::new();
        let theme = service
            .current_token_theme()
            .expect("the vs theme's rules are legal");
        *current.borrow_mut() = Some(theme.clone());
        theme
    })
}

/// `TokenTheme.match` without the language, under the current theme.
pub(crate) fn metadata(token_type: &str) -> u32 {
    current_token_theme().match_token(0, token_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(token: &str, foreground: Option<&str>, font_style: Option<&str>) -> TokenThemeRule {
        TokenThemeRule {
            token: token.to_string(),
            foreground: foreground.map(str::to_string),
            background: None,
            font_style: font_style.map(str::to_string),
        }
    }

    #[test]
    fn colour_ids_follow_first_use_and_alpha_is_dropped() {
        let theme = TokenTheme::create(
            &[
                rule("", Some("000000"), None),
                rule("keyword", Some("0000FF80"), None),
                rule("string", Some("#a31515"), None),
            ],
            &[],
        )
        .unwrap();
        // Default foreground 1, default background 2, then keyword and string.
        assert_eq!(metadata_foreground(theme.match_token(0, "keyword.js")), 3);
        assert_eq!(metadata_foreground(theme.match_token(0, "string.js")), 4);
        assert_eq!(metadata_foreground(theme.match_token(0, "identifier.js")), 1);
        assert_eq!(metadata_background(theme.match_token(0, "keyword.js")), 2);
        let css = generate_tokens_css(theme.color_map());
        assert!(css.starts_with(".mtk1 { color: #000000; }\n.mtk2 { color: #ffffff; }"));
        assert!(css.contains(".mtk3 { color: #0000ff; }"));
    }

    #[test]
    fn deeper_rules_override_and_unknown_segments_keep_the_parent() {
        let mut service = ThemeService::new();
        let theme = service.current_token_theme().unwrap();
        let keyword_flow = theme.match_token(0, "keyword.flow.js");
        assert_eq!(
            theme.color_map()[metadata_foreground(keyword_flow) as usize]
                .unwrap()
                .css(),
            "#af00db"
        );
        assert_eq!(
            theme.match_token(0, "keyword.js"),
            theme.match_token(0, "keyword.operator.js")
        );
        assert_eq!(
            theme.match_token(0, "identifier.js") & !(0x3 << 8),
            theme.match_token(0, "delimiter.js") & !(0x3 << 8)
        );
        assert_ne!(
            theme.match_token(0, "identifier.js"),
            theme.match_token(0, "delimiter.html")
        );
        // `metatag.php` is bold from its own rule and coloured by `metatag`.
        let metatag = theme.match_token(0, "metatag.php");
        assert_eq!(metadata_font_style(metatag), 2);
        assert_eq!(
            theme.color_map()[metadata_foreground(metatag) as usize]
                .unwrap()
                .css(),
            "#e00000"
        );
    }

    #[test]
    fn standard_token_types_come_from_whole_words() {
        assert_eq!(standard_token_type("comment.doc"), STD_COMMENT);
        assert_eq!(standard_token_type("regexp.js"), STD_REGEX);
        assert_eq!(standard_token_type("substring"), STD_OTHER);
        assert_eq!(standard_token_type("a.string-b"), STD_STRING);
    }

    #[test]
    fn illegal_colours_and_theme_names_throw_as_monaco() {
        assert_eq!(
            TokenTheme::create(&[rule("keyword", Some("blue"), None)], &[])
                .err()
                .as_deref(),
            Some("Illegal value for token color: blue")
        );
        let mut service = ThemeService::new();
        let data = ThemeData {
            base: "vs".to_string(),
            ..Default::default()
        };
        assert_eq!(
            service.define_theme("my theme", data.clone()).err().as_deref(),
            Some("Illegal theme name!")
        );
        let bad_base = ThemeData {
            base: "nope".to_string(),
            ..Default::default()
        };
        assert_eq!(
            service.define_theme("mine", bad_base).err().as_deref(),
            Some("Illegal theme base!")
        );
        // A built-in name may have any base.
        assert!(service.define_theme("vs", data).is_ok());
    }

    #[test]
    fn set_theme_falls_back_and_redefining_the_current_theme_refreshes_it() {
        let mut service = ThemeService::new();
        assert!(!service.set_theme("vs"));
        assert!(service.set_theme("vs-dark"));
        assert_eq!(service.current().name, "vs-dark");
        assert!(service.set_theme("unknown"));
        assert_eq!(service.current().name, "vs");
        let data = ThemeData {
            base: "vs".to_string(),
            inherit: true,
            rules: Some(vec![rule("keyword", Some("FF0000"), None)]),
            encoded_tokens_colors: None,
            colors: Some(vec![]),
        };
        assert!(!service.define_theme("mine", data).unwrap());
        assert!(service.set_theme("mine"));
        assert_eq!(service.current().id, "vs mine");
        let theme = service.current_token_theme().unwrap();
        assert_eq!(
            theme.color_map()[metadata_foreground(theme.match_token(0, "keyword")) as usize]
                .unwrap()
                .css(),
            "#ff0000"
        );
    }

    #[test]
    fn editor_colours_become_the_default_rule() {
        let mut service = ThemeService::new();
        let data = ThemeData {
            base: "vs-dark".to_string(),
            inherit: true,
            rules: Some(vec![]),
            encoded_tokens_colors: None,
            colors: Some(vec![
                ("editor.foreground".to_string(), "#112233".to_string()),
                ("editor.background".to_string(), "#445566".to_string()),
            ]),
        };
        service.define_theme("mine", data).unwrap();
        service.set_theme("mine");
        let theme = service.current_token_theme().unwrap();
        let plain = theme.match_token(0, "identifier");
        assert_eq!(
            theme.color_map()[metadata_foreground(plain) as usize]
                .unwrap()
                .css(),
            "#112233"
        );
        assert_eq!(
            theme.color_map()[metadata_background(plain) as usize]
                .unwrap()
                .css(),
            "#445566"
        );
        // Inherited rules are still there.
        let keyword = theme.match_token(0, "keyword");
        assert_eq!(
            theme.color_map()[metadata_foreground(keyword) as usize]
                .unwrap()
                .css(),
            "#569cd6"
        );
    }
}
