//! The `editorScroll` and `revealLine` commands (`coreCommands.js`).

use serde_json::Value;

/// What a scroll command does to the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    /// So many lines of the view down (up when negative).
    Lines(i64),
    /// The model line so far from the first one in view goes to the top.
    FromTopLine(i64),
    /// To the top of the file.
    Top,
    /// To the view line so far above the file's line count.
    Bottom,
    /// So many columns to the right (left when negative).
    Columns(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub scroll: Scroll,
    /// Whether the cursor follows into the view.
    pub reveal_cursor: bool,
    pub select: bool,
}

/// `Math.max(1, Math.floor(height / lineHeight) - 2)`.
pub fn page_size(height: f64, line_height: f64) -> i64 {
    ((height / line_height).floor() as i64 - 2).max(1)
}

/// `EditorScroll_.parse` and the choice of direction: `None` for arguments that do nothing.
pub fn editor_scroll(args: &Value, page_size: i64) -> Option<Plan> {
    let args = args.as_object()?;
    let optional = |key: &str, fits: fn(&Value) -> bool| args.get(key).is_none_or(fits);
    if !args.get("to").is_some_and(Value::is_string)
        || !optional("by", Value::is_string)
        || !optional("value", Value::is_number)
        || !optional("revealCursor", Value::is_boolean)
    {
        return None;
    }
    let (sign, sideways) = match args["to"].as_str()? {
        "up" => (-1, false),
        "down" => (1, false),
        "left" => (-1, true),
        "right" => (1, true),
        _ => return None,
    };
    let value = args.get("value").and_then(Value::as_f64).filter(|v| *v != 0.0).unwrap_or(1.0).floor() as i64;
    let unit = args.get("by").and_then(Value::as_str).unwrap_or_default();
    // Columns go sideways; every other unit, and no unit, goes up and down.
    if (unit == "column") != sideways {
        return None;
    }
    let scroll = match unit {
        "column" => Scroll::Columns(sign * value),
        "line" => Scroll::FromTopLine(sign * value),
        "editor" if sign < 0 => Scroll::Top,
        "editor" => Scroll::Bottom,
        "page" => Scroll::Lines(sign * value * page_size),
        // `Math.round` of the half.
        "halfPage" => Scroll::Lines(sign * value * ((page_size + 1) / 2)),
        _ => Scroll::Lines(sign * value),
    };
    let flag = |key: &str| {
        args.get(key).is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false)) && v.as_f64() != Some(0.0))
    };
    Some(Plan { scroll, reveal_cursor: flag("revealCursor"), select: flag("select") })
}

/// `revealLine`'s arguments: the line, counted from 1, and Monaco's reveal type.
pub fn reveal_line(args: &Value, line_count: i64) -> (i64, u8) {
    let line = match args.get("lineNumber") {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) as i64,
        // `parseInt`: the leading digits.
        Some(Value::String(s)) => {
            let s = s.trim_start();
            let (sign, digits) = match s.strip_prefix('-') {
                Some(rest) => (-1, rest),
                None => (1, s.strip_prefix('+').unwrap_or(s)),
            };
            let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
            digits[..end].parse::<i64>().map_or(0, |n| sign * n)
        }
        _ => 0,
    };
    let at = match args.get("at").and_then(Value::as_str) {
        Some("top") => 3,
        Some("center") => 1,
        Some("bottom") => 4,
        _ => 0,
    };
    (line.saturating_add(1).clamp(1, line_count.max(1)), at)
}

/// Where a cursor on view line `line` goes when the lines `first..=last` are the whole ones in
/// view: `None` where it stays. `surrounding` is the padding the options ask for.
pub fn cursor_into_view(line: i64, first: i64, last: i64, surrounding: i64) -> Option<i64> {
    let padding = surrounding.min((last - first + 1) / 2);
    let (mut first, mut last) = (first, last);
    let (padded_first, padded_last) = (first + padding, last - (padding - 1).max(0));
    if padding != 0 && padded_first <= padded_last {
        (first, last) = (padded_first, padded_last);
    }
    if first <= line && line <= last - 1 {
        None
    } else if line > last - 1 {
        Some(last - 1)
    } else {
        Some(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_as_monaco_does() {
        let scroll = |args| editor_scroll(&args, 20).map(|p| p.scroll);
        assert_eq!(scroll(json!({"to": "up"})), Some(Scroll::Lines(-1)));
        assert_eq!(scroll(json!({"to": "down", "by": "page", "value": 2})), Some(Scroll::Lines(40)));
        assert_eq!(scroll(json!({"to": "down", "by": "halfPage"})), Some(Scroll::Lines(10)));
        assert_eq!(scroll(json!({"to": "down", "by": "line", "value": 0})), Some(Scroll::FromTopLine(1)));
        assert_eq!(scroll(json!({"to": "up", "by": "editor"})), Some(Scroll::Top));
        assert_eq!(scroll(json!({"to": "left", "by": "column", "value": 3})), Some(Scroll::Columns(-3)));
        assert_eq!(scroll(json!({"to": "left"})), None);
        assert_eq!(scroll(json!({"to": "up", "by": "column"})), None);
        assert_eq!(scroll(json!({"by": "page"})), None);
    }

    #[test]
    fn reveals_a_line_counted_from_zero() {
        assert_eq!(reveal_line(&json!({"lineNumber": 4, "at": "top"}), 10), (5, 3));
        assert_eq!(reveal_line(&json!({"lineNumber": "7px"}), 10), (8, 0));
        assert_eq!(reveal_line(&json!({}), 10), (1, 0));
        assert_eq!(reveal_line(&json!({"lineNumber": 99}), 10), (10, 0));
    }

    #[test]
    fn moves_an_outside_cursor_into_view() {
        assert_eq!(cursor_into_view(5, 1, 20, 0), None);
        assert_eq!(cursor_into_view(30, 1, 20, 0), Some(19));
        assert_eq!(cursor_into_view(1, 10, 29, 5), Some(15));
        assert_eq!(cursor_into_view(20, 1, 20, 0), Some(19));
    }
}
