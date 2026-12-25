//! The color picker core: `base/common/color.js` (RGBA/HSLA/HSVA
//! conversions and CSS formats), `defaultDocumentColorsComputer.js`
//! (the default provider's detection), the default presentations of
//! `defaultDocumentColorProvider.js`, and the presentation guess of
//! `colorPickerModel.js`. The shell owns providers, decorations and
//! the picker sessions; the widget DOM is in the wasm crate.

use serde_json::{json, Value};

fn round_float(number: f64, decimal_points: i32) -> f64 {
    let decimal = 10f64.powi(decimal_points);
    (number * decimal).round() / decimal
}

/// JS `Math.round`: halves round toward positive infinity, unlike
/// Rust's `f64::round` for negative halves (colors are non-negative,
/// but keep the exact semantics).
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgba {
    pub r: i32,
    pub g: i32,
    pub b: i32,
    pub a: f64,
}

impl Rgba {
    pub fn new(r: f64, g: f64, b: f64, a: f64) -> Rgba {
        Rgba {
            r: (r.min(255.0).max(0.0)) as i32,
            g: (g.min(255.0).max(0.0)) as i32,
            b: (b.min(255.0).max(0.0)) as i32,
            a: round_float(a.min(1.0).max(0.0), 3),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hsla {
    pub h: i32,
    pub s: f64,
    pub l: f64,
    pub a: f64,
}

impl Hsla {
    pub fn new(h: f64, s: f64, l: f64, a: f64) -> Hsla {
        Hsla {
            h: h.min(360.0).max(0.0) as i32,
            s: round_float(s.min(1.0).max(0.0), 3),
            l: round_float(l.min(1.0).max(0.0), 3),
            a: round_float(a.min(1.0).max(0.0), 3),
        }
    }

    pub fn from_rgba(rgba: Rgba) -> Hsla {
        let r = rgba.r as f64 / 255.0;
        let g = rgba.g as f64 / 255.0;
        let b = rgba.b as f64 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let mut h = 0.0;
        let mut s = 0.0;
        let l = (min + max) / 2.0;
        let chroma = max - min;
        if chroma > 0.0 {
            s = (if l <= 0.5 {
                chroma / (2.0 * l)
            } else {
                chroma / (2.0 - 2.0 * l)
            })
            .min(1.0);
            if max == r {
                h = (g - b) / chroma + if g < b { 6.0 } else { 0.0 };
            } else if max == g {
                h = (b - r) / chroma + 2.0;
            } else {
                h = (r - g) / chroma + 4.0;
            }
            h *= 60.0;
            h = js_round(h);
        }
        Hsla::new(h, s, l, rgba.a)
    }

    fn hue2rgb(p: f64, q: f64, mut t: f64) -> f64 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 1.0 / 2.0 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    }

    pub fn to_rgba(self) -> Rgba {
        let h = self.h as f64 / 360.0;
        let (s, l, a) = (self.s, self.l, self.a);
        let (r, g, b);
        if s == 0.0 {
            r = l;
            g = l;
            b = l;
        } else {
            let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
            let p = 2.0 * l - q;
            r = Hsla::hue2rgb(p, q, h + 1.0 / 3.0);
            g = Hsla::hue2rgb(p, q, h);
            b = Hsla::hue2rgb(p, q, h - 1.0 / 3.0);
        }
        Rgba::new(
            js_round(r * 255.0),
            js_round(g * 255.0),
            js_round(b * 255.0),
            a,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hsva {
    pub h: i32,
    pub s: f64,
    pub v: f64,
    pub a: f64,
}

impl Hsva {
    pub fn new(h: f64, s: f64, v: f64, a: f64) -> Hsva {
        Hsva {
            h: h.min(360.0).max(0.0) as i32,
            s: round_float(s.min(1.0).max(0.0), 3),
            v: round_float(v.min(1.0).max(0.0), 3),
            a: round_float(a.min(1.0).max(0.0), 3),
        }
    }

    pub fn from_rgba(rgba: Rgba) -> Hsva {
        let r = rgba.r as f64 / 255.0;
        let g = rgba.g as f64 / 255.0;
        let b = rgba.b as f64 / 255.0;
        let cmax = r.max(g).max(b);
        let cmin = r.min(g).min(b);
        let delta = cmax - cmin;
        let s = if cmax == 0.0 { 0.0 } else { delta / cmax };
        let m = if delta == 0.0 {
            0.0
        } else if cmax == r {
            (((g - b) / delta) % 6.0 + 6.0) % 6.0
        } else if cmax == g {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        };
        Hsva::new(js_round(m * 60.0), s, cmax, rgba.a)
    }

    pub fn to_rgba(self) -> Rgba {
        let (h, s, v, a) = (self.h as f64, self.s, self.v, self.a);
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = v - c;
        let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
        if h < 60.0 {
            r = c;
            g = x;
        } else if h < 120.0 {
            r = x;
            g = c;
        } else if h < 180.0 {
            g = c;
            b = x;
        } else if h < 240.0 {
            g = x;
            b = c;
        } else if h < 300.0 {
            r = x;
            b = c;
        } else if h <= 360.0 {
            r = c;
            b = x;
        }
        Rgba::new(
            js_round((r + m) * 255.0),
            js_round((g + m) * 255.0),
            js_round((b + m) * 255.0),
            a,
        )
    }
}

/// A Monaco `Color`: the RGBA plus the HSLA/HSVA it was constructed
/// from, when it was (the getters return the preserved value).
#[derive(Clone, Copy, Debug)]
pub struct Color {
    pub rgba: Rgba,
    hsla: Option<Hsla>,
    hsva: Option<Hsva>,
}

impl Color {
    pub fn from_rgba(rgba: Rgba) -> Color {
        Color { rgba, hsla: None, hsva: None }
    }
    pub fn from_hsla(hsla: Hsla) -> Color {
        Color { rgba: hsla.to_rgba(), hsla: Some(hsla), hsva: None }
    }
    pub fn from_hsva(hsva: Hsva) -> Color {
        Color { rgba: hsva.to_rgba(), hsla: None, hsva: Some(hsva) }
    }
    pub fn hsla(&self) -> Hsla {
        self.hsla.unwrap_or_else(|| Hsla::from_rgba(self.rgba))
    }
    pub fn hsva(&self) -> Hsva {
        self.hsva.unwrap_or_else(|| Hsva::from_rgba(self.rgba))
    }
    pub fn is_lighter(&self) -> bool {
        let yiq = (self.rgba.r as f64 * 299.0
            + self.rgba.g as f64 * 587.0
            + self.rgba.b as f64 * 114.0)
            / 1000.0;
        yiq >= 128.0
    }
    pub fn equals(&self, other: &Color) -> bool {
        self.rgba == other.rgba && self.hsla() == other.hsla() && self.hsva() == other.hsva()
    }

    // `Color.Format.CSS`.
    pub fn format_rgb(&self) -> String {
        if self.rgba.a == 1.0 {
            format!("rgb({}, {}, {})", self.rgba.r, self.rgba.g, self.rgba.b)
        } else {
            self.format_rgba()
        }
    }
    pub fn format_rgba(&self) -> String {
        // `+(a).toFixed(2)`: two decimals, trailing zeros dropped.
        let a = format!("{:.2}", self.rgba.a);
        let a = a.trim_end_matches('0').trim_end_matches('.');
        format!("rgba({}, {}, {}, {})", self.rgba.r, self.rgba.g, self.rgba.b, a)
    }
    pub fn format_hsl(&self) -> String {
        let hsla = self.hsla();
        if hsla.a == 1.0 {
            format!(
                "hsl({}, {}%, {}%)",
                hsla.h,
                js_round(hsla.s * 100.0) as i64,
                js_round(hsla.l * 100.0) as i64
            )
        } else {
            self.format_hsla()
        }
    }
    pub fn format_hsla(&self) -> String {
        let hsla = self.hsla();
        format!(
            "hsla({}, {}%, {}%, {:.2})",
            hsla.h,
            js_round(hsla.s * 100.0) as i64,
            js_round(hsla.l * 100.0) as i64,
            hsla.a
        )
    }
    pub fn format_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.rgba.r, self.rgba.g, self.rgba.b)
    }
    pub fn format_hex_a(&self, compact: bool) -> String {
        if compact && self.rgba.a == 1.0 {
            return self.format_hex();
        }
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            self.rgba.r,
            self.rgba.g,
            self.rgba.b,
            js_round(self.rgba.a * 255.0) as i64
        )
    }
    pub fn format_css(&self) -> String {
        if self.rgba.a == 1.0 {
            self.format_hex()
        } else {
            self.format_rgba()
        }
    }

    /// The state the shell keeps for a picker color.
    pub fn to_json(&self) -> Value {
        let hsla = self.hsla();
        let hsva = self.hsva();
        json!({
            "rgba": [self.rgba.r, self.rgba.g, self.rgba.b, self.rgba.a],
            "hsla": [hsla.h, hsla.s, hsla.l, hsla.a],
            "hsva": [hsva.h, hsva.s, hsva.v, hsva.a],
            "css": self.format_css(),
            "rgb": self.format_rgb(),
            "hsl": self.format_hsl(),
            "hex": self.format_hex_a(true),
            "isLighter": self.is_lighter(),
        })
    }
}

fn parse_hex_digit(ch: u16) -> i32 {
    match ch {
        48..=57 => (ch - 48) as i32,
        97..=102 => (ch - 97 + 10) as i32,
        65..=70 => (ch - 65 + 10) as i32,
        _ => 0,
    }
}

/// `Color.Format.CSS.parseHex`.
pub fn parse_hex(hex: &str) -> Option<Color> {
    let units: Vec<u16> = hex.encode_utf16().collect();
    if units.is_empty() || units[0] != 35 {
        return None;
    }
    let d = |i: usize| parse_hex_digit(units[i]) as f64;
    match units.len() {
        7 => Some(Color::from_rgba(Rgba::new(
            16.0 * d(1) + d(2),
            16.0 * d(3) + d(4),
            16.0 * d(5) + d(6),
            1.0,
        ))),
        9 => Some(Color::from_rgba(Rgba::new(
            16.0 * d(1) + d(2),
            16.0 * d(3) + d(4),
            16.0 * d(5) + d(6),
            (16.0 * d(7) + d(8)) / 255.0,
        ))),
        4 => Some(Color::from_rgba(Rgba::new(
            17.0 * d(1),
            17.0 * d(2),
            17.0 * d(3),
            1.0,
        ))),
        5 => Some(Color::from_rgba(Rgba::new(
            17.0 * d(1),
            17.0 * d(2),
            17.0 * d(3),
            17.0 * d(4) / 255.0,
        ))),
        _ => None,
    }
}

// -- Default document colors (`defaultDocumentColorsComputer.js`) ---

fn is_word(ch: u16) -> bool {
    ch == 95 || (48..=57).contains(&ch) || (65..=90).contains(&ch) || (97..=122).contains(&ch)
}

fn is_space(ch: u16) -> bool {
    // JS `\s`.
    matches!(ch, 9..=13 | 32 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

/// A parameter-list parser over UTF-16 units, mirroring the
/// validation regexes of `computeColors`.
struct Params<'a> {
    units: &'a [u16],
    pos: usize,
}

impl<'a> Params<'a> {
    fn skip_spaces(&mut self) {
        while self.pos < self.units.len() && is_space(self.units[self.pos]) {
            self.pos += 1;
        }
    }
    fn peek(&self) -> Option<u16> {
        self.units.get(self.pos).copied()
    }
    fn eat(&mut self, ch: u16) -> bool {
        if self.peek() == Some(ch) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    /// `\s*[\s,]\s*`: at least one space or comma.
    fn separator(&mut self) -> bool {
        let start = self.pos;
        self.skip_spaces();
        if self.eat(44) {
            self.skip_spaces();
            return true;
        }
        if self.pos > start {
            return true;
        }
        false
    }
    /// `(25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9][0-9]|[0-9])`
    fn byte(&mut self) -> Option<f64> {
        let digits: String = self.units[self.pos..]
            .iter()
            .take_while(|&&c| (48..=57).contains(&c))
            .map(|&c| c as u8 as char)
            .collect();
        for len in (1..=digits.len().min(3)).rev() {
            let text = &digits[..len];
            let value: i32 = text.parse().ok()?;
            let valid = match len {
                3 => (100..=255).contains(&value),
                2 => !text.starts_with('0'),
                _ => true,
            };
            if valid {
                // A longer digit run the regex would leave behind
                // fails the following separator/close check, as the
                // regex backtracking does.
                self.pos += len;
                return Some(value as f64);
            }
        }
        None
    }
    /// `(0[.][0-9]+|[.][0-9]+|[01][.]|[01])` (rgba) and the hsla
    /// variant `[01][.]0*`.
    fn alpha(&mut self, hsla: bool) -> Option<f64> {
        let rest: String = self.units[self.pos..]
            .iter()
            .map(|&c| if c < 128 { c as u8 as char } else { '?' })
            .collect();
        let bytes = rest.as_bytes();
        let mut take = |len: usize| -> Option<f64> {
            let text = &rest[..len];
            let value: f64 = text.parse().ok()?;
            self.pos += len;
            Some(value)
        };
        // 0.[0-9]+
        if bytes.starts_with(b"0.") && bytes.get(2).is_some_and(|c| c.is_ascii_digit()) {
            let len = 2 + bytes[2..].iter().take_while(|c| c.is_ascii_digit()).count();
            return take(len);
        }
        // .[0-9]+
        if bytes.starts_with(b".") && bytes.get(1).is_some_and(|c| c.is_ascii_digit()) {
            let len = 1 + bytes[1..].iter().take_while(|c| c.is_ascii_digit()).count();
            return take(len);
        }
        // [01][.] (rgba) / [01][.]0* (hsla)
        if matches!(bytes.first(), Some(b'0') | Some(b'1')) && bytes.get(1) == Some(&b'.') {
            if hsla {
                let len = 2 + bytes[2..].iter().take_while(|&&c| c == b'0').count();
                return take(len);
            }
            return take(2);
        }
        // [01]
        if matches!(bytes.first(), Some(b'0') | Some(b'1')) {
            return take(1);
        }
        None
    }
    /// `((?:360(?:\.0+)?|(?:36[0]|3[0-5][0-9]|[12][0-9][0-9]|[1-9]?[0-9])(?:\.\d+)?))`
    fn hue(&mut self) -> Option<f64> {
        let rest: String = self.units[self.pos..]
            .iter()
            .map(|&c| if c < 128 { c as u8 as char } else { '?' })
            .collect();
        let bytes = rest.as_bytes();
        let int_len = bytes.iter().take_while(|c| c.is_ascii_digit()).count();
        if int_len == 0 || int_len > 3 {
            return None;
        }
        let int_text = &rest[..int_len];
        let int_value: i32 = int_text.parse().ok()?;
        let int_valid = match int_len {
            3 => (100..=360).contains(&int_value),
            2 => !int_text.starts_with('0'),
            _ => true,
        };
        if !int_valid {
            return None;
        }
        let mut len = int_len;
        if bytes.get(len) == Some(&b'.') {
            let frac: Vec<u8> = bytes[len + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .copied()
                .collect();
            if int_value == 360 {
                if frac.is_empty() || frac.iter().any(|&c| c != b'0') {
                    return None;
                }
            } else if frac.is_empty() {
                return None;
            }
            len += 1 + frac.len();
        }
        let value: f64 = rest[..len].parse().ok()?;
        self.pos += len;
        Some(value)
    }
    /// `(100(?:\.0+)?|\d{1,2}[.]\d*|\d{1,2})%`
    fn percent(&mut self) -> Option<f64> {
        let rest: String = self.units[self.pos..]
            .iter()
            .map(|&c| if c < 128 { c as u8 as char } else { '?' })
            .collect();
        let bytes = rest.as_bytes();
        let int_len = bytes.iter().take_while(|c| c.is_ascii_digit()).count();
        if int_len == 0 || int_len > 3 {
            return None;
        }
        let int_value: i32 = rest[..int_len].parse().ok()?;
        let mut len = int_len;
        if int_len == 3 {
            if int_value != 100 {
                return None;
            }
            if bytes.get(len) == Some(&b'.') {
                let frac: Vec<u8> = bytes[len + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .copied()
                    .collect();
                if frac.is_empty() || frac.iter().any(|&c| c != b'0') {
                    return None;
                }
                len += 1 + frac.len();
            }
        } else if bytes.get(len) == Some(&b'.') {
            let frac_len = bytes[len + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            len += 1 + frac_len;
        }
        if bytes.get(len) != Some(&b'%') {
            return None;
        }
        let value: f64 = rest[..len].parse().ok()?;
        self.pos += len + 1;
        Some(value)
    }
    /// The alpha separator `(?:[\s,]|\s*\/)\s*`.
    fn alpha_separator(&mut self) -> bool {
        // `(?:[\s,]|\s*\/)\s*` with backtracking: ` / ` takes the
        // slash alternative.
        let save = self.pos;
        self.skip_spaces();
        if self.eat(47) {
            self.skip_spaces();
            return true;
        }
        self.pos = save;
        if self.peek().is_some_and(is_space) || self.peek() == Some(44) {
            self.pos += 1;
            self.skip_spaces();
            return true;
        }
        false
    }
    fn close(&mut self) -> bool {
        self.skip_spaces();
        self.eat(41) && self.pos == self.units.len()
    }
}

fn parse_rgb_params(units: &[u16], alpha: bool) -> Option<(f64, f64, f64, f64)> {
    let mut p = Params { units, pos: 0 };
    if !p.eat(40) {
        return None;
    }
    p.skip_spaces();
    let r = p.byte()?;
    if !p.separator() {
        return None;
    }
    let g = p.byte()?;
    if !p.separator() {
        return None;
    }
    let b = p.byte()?;
    let a = if alpha {
        if !p.alpha_separator() {
            return None;
        }
        p.alpha(false)?
    } else {
        1.0
    };
    if !p.close() {
        return None;
    }
    Some((r, g, b, a))
}

fn parse_hsl_params(units: &[u16], alpha: bool) -> Option<(f64, f64, f64, f64)> {
    let mut p = Params { units, pos: 0 };
    if !p.eat(40) {
        return None;
    }
    p.skip_spaces();
    let h = p.hue()?;
    if !p.separator() {
        return None;
    }
    let s = p.percent()?;
    if !p.separator() {
        return None;
    }
    let l = p.percent()?;
    let a = if alpha {
        if !p.alpha_separator() {
            return None;
        }
        p.alpha(true)?
    } else {
        1.0
    };
    if !p.close() {
        return None;
    }
    Some((h, s, l, a))
}

fn color_info(line: usize, start: usize, end: usize, rgba: Rgba) -> Value {
    json!({
        "range": {
            "startLineNumber": line,
            "startColumn": start + 1,
            "endLineNumber": line,
            "endColumn": end + 1,
        },
        "color": {
            "red": rgba.r as f64 / 255.0,
            "green": rgba.g as f64 / 255.0,
            "blue": rgba.b as f64 / 255.0,
            "alpha": rgba.a,
        },
    })
}

/// `computeDefaultDocumentColors` over the model's lines: hex,
/// rgb/rgba and hsl/hsla (comma and CSS Level 4 space/slash forms),
/// with the initial-validation context rules.
pub fn compute_default_colors(lines: &[String]) -> Value {
    let mut result = Vec::new();
    for (index, text) in lines.iter().enumerate() {
        // A color needs a '#' or an rgb/hsl scheme; most lines of a
        // large file have neither.
        if !text.contains('#') && !text.contains("rgb") && !text.contains("hsl") {
            continue;
        }
        let line: Vec<u16> = text.encode_utf16().collect();
        let len = line.len();
        let mut i = 0usize;
        while i < len {
            let mut matched: Option<usize> = None;
            // \b(rgb|rgba|hsl|hsla)(\([0-9\s,.%/]*\))
            if i == 0 || !is_word(line[i - 1]) {
                for scheme in ["rgba", "rgb", "hsla", "hsl"] {
                    let units: Vec<u16> = scheme.encode_utf16().collect();
                    if line[i..].starts_with(&units)
                        && line.get(i + units.len()) == Some(&40)
                    {
                        let mut j = i + units.len() + 1;
                        while j < len
                            && ((48..=57).contains(&line[j])
                                || is_space(line[j])
                                || matches!(line[j], 44 | 46 | 37 | 47))
                        {
                            j += 1;
                        }
                        if j < len && line[j] == 41 {
                            let params = &line[i + units.len()..=j];
                            let info = match scheme {
                                "rgb" => parse_rgb_params(params, false)
                                    .map(|(r, g, b, a)| Rgba::new(r, g, b, a)),
                                "rgba" => parse_rgb_params(params, true)
                                    .map(|(r, g, b, a)| Rgba::new(r, g, b, a)),
                                "hsl" => parse_hsl_params(params, false).map(|(h, s, l, a)| {
                                    Color::from_hsla(Hsla::new(h, s / 100.0, l / 100.0, a)).rgba
                                }),
                                _ => parse_hsl_params(params, true).map(|(h, s, l, a)| {
                                    Color::from_hsla(Hsla::new(h, s / 100.0, l / 100.0, a)).rgba
                                }),
                            };
                            if let Some(rgba) = info {
                                result.push(color_info(index + 1, i, j + 1, rgba));
                            }
                            matched = Some(j + 1);
                        }
                        break;
                    }
                }
            }
            if let Some(end) = matched {
                i = end;
                continue;
            }
            // Hex: at line start, or after a quote/whitespace, and
            // followed by whitespace, a quote, `;,)` or the end.
            if line[i] == 35
                && (i == 0 || matches!(line[i - 1], 39 | 34) || is_space(line[i - 1]))
            {
                for digits in [3usize, 4, 6, 8] {
                    let end = i + 1 + digits;
                    if end > len {
                        continue;
                    }
                    if !line[i + 1..end]
                        .iter()
                        .all(|&c| (48..=57).contains(&c) || (65..=70).contains(&c) || (97..=102).contains(&c))
                    {
                        continue;
                    }
                    let followed = end == len
                        || matches!(line[end], 39 | 34 | 59 | 44 | 41)
                        || is_space(line[end]);
                    if !followed {
                        continue;
                    }
                    let text = String::from_utf16_lossy(&line[i..end]);
                    if let Some(color) = parse_hex(&text) {
                        result.push(color_info(index + 1, i, end, color.rgba));
                    }
                    matched = Some(end);
                    break;
                }
                if let Some(end) = matched {
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
    }
    Value::Array(result)
}

/// The default provider's presentations: rgb, hsl, hex-with-alpha.
pub fn default_presentations(range: &Value, red: f64, green: f64, blue: f64, alpha: f64) -> Value {
    let color = Color::from_rgba(Rgba::new(
        js_round(255.0 * red),
        js_round(255.0 * green),
        js_round(255.0 * blue),
        alpha,
    ));
    let labels = [
        color.format_rgb(),
        color.format_hsl(),
        color.format_hex_a(true),
    ];
    Value::Array(
        labels
            .into_iter()
            .map(|label| {
                json!({
                    "label": label,
                    "textEdit": { "range": range, "text": label },
                })
            })
            .collect(),
    )
}

/// `ColorPickerModel.guessColorPresentation`: the index it selects,
/// or -1 to keep the current one.
pub fn guess_presentation(labels: &[String], original_text: &str) -> i64 {
    let lower = original_text.to_lowercase();
    for (i, label) in labels.iter().enumerate() {
        if lower == *label {
            return i as i64;
        }
    }
    let prefix = lower.split('(').next().unwrap_or("").to_string();
    for (i, label) in labels.iter().enumerate() {
        if label.to_lowercase().starts_with(&prefix) {
            return i as i64;
        }
    }
    -1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_and_formats() {
        let red = Color::from_rgba(Rgba::new(255.0, 0.0, 0.0, 1.0));
        assert_eq!(red.format_rgb(), "rgb(255, 0, 0)");
        assert_eq!(red.format_hsl(), "hsl(0, 100%, 50%)");
        assert_eq!(red.format_hex_a(true), "#ff0000");
        assert_eq!(red.hsva(), Hsva::new(0.0, 1.0, 1.0, 1.0));
        let translucent = Color::from_rgba(Rgba::new(10.0, 20.0, 30.0, 0.5));
        assert_eq!(translucent.format_rgb(), "rgba(10, 20, 30, 0.5)");
        assert_eq!(translucent.format_hsl(), "hsla(210, 50%, 8%, 0.50)");
        assert_eq!(translucent.format_hex_a(true), "#0a141e80");
        assert_eq!(translucent.format_css(), "rgba(10, 20, 30, 0.5)");
        let from_hsv = Color::from_hsva(Hsva::new(120.0, 1.0, 1.0, 1.0));
        assert_eq!(from_hsv.rgba, Rgba::new(0.0, 255.0, 0.0, 1.0));
        assert_eq!(from_hsv.hsva().h, 120);
        assert!(Color::from_rgba(Rgba::new(255.0, 255.0, 255.0, 1.0)).is_lighter());
        assert!(!red.is_lighter());
    }

    #[test]
    fn default_detection() {
        let lines = vec![
            "a: #f00; b: #ff000080; c:#00ff00 d: x#123456".to_string(),
            "rgb(1, 2, 3) rgba(4 5 6 / 0.25) hsl(120, 100%, 50%) hsla(240 100% 50% / .5)"
                .to_string(),
            "rgb(300, 0, 0) rgb(01, 2, 3) #12345 #1234567 hsl(361, 0%, 0%)".to_string(),
        ];
        let colors = compute_default_colors(&lines);
        let found: Vec<(i64, i64, f64)> = colors
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["range"]["startLineNumber"].as_i64().unwrap(),
                    c["range"]["startColumn"].as_i64().unwrap(),
                    c["color"]["alpha"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            found,
            vec![
                (1, 4, 1.0),
                (1, 13, 0.502),
                (2, 1, 1.0),
                (2, 14, 0.25),
                (2, 33, 1.0),
                (2, 53, 0.5),
            ]
        );
        // hsl(120,100%,50%) is pure green.
        assert_eq!(colors[4]["color"]["green"], json!(1.0));
    }

    #[test]
    fn presentations_and_guess() {
        let range = json!({"startLineNumber":1,"startColumn":1,"endLineNumber":1,"endColumn":8});
        let presentations = default_presentations(&range, 1.0, 0.0, 0.0, 1.0);
        let labels: Vec<&str> = presentations
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, vec!["rgb(255, 0, 0)", "hsl(0, 100%, 50%)", "#ff0000"]);
        let owned: Vec<String> = labels.iter().map(|s| s.to_string()).collect();
        assert_eq!(guess_presentation(&owned, "#FF0000"), 2);
        assert_eq!(guess_presentation(&owned, "#ff0000"), 2);
        assert_eq!(guess_presentation(&owned, "hsl(0, 100%, 50%)"), 1);
        assert_eq!(guess_presentation(&owned, "rgb(1,2,3)"), 0);
    }
}
