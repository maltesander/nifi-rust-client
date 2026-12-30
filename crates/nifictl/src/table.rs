use std::io::{self, Write};

use comfy_table::presets::{ASCII_BORDERS_ONLY_CONDENSED, UTF8_FULL_CONDENSED};
use comfy_table::{Table, TableStyle};
use serde_json::Value;

use crate::output::{json_text, printable};

/// Pick the table style.
///
/// Tables never use color, so [NO_COLOR] needs no special handling for that.
/// It usually also means a plain environment such as a CI log, so the table
/// is drawn with ASCII borders when it is set.
///
/// [NO_COLOR]: https://no-color.org/
fn preset() -> TableStyle {
    if std::env::var_os("NO_COLOR").is_some() {
        ASCII_BORDERS_ONLY_CONDENSED
    } else {
        UTF8_FULL_CONDENSED
    }
}

/// Format a JSON value for a table cell.
fn format_value(v: &Value) -> io::Result<String> {
    Ok(match v {
        Value::String(s) => printable(s).into_owned(),
        Value::Null => "-".to_string(),
        other => json_text(other, false)?,
    })
}

/// Render an object as a table of fields and values, and anything else as
/// pretty-printed JSON.
pub fn render(val: &Value, writer: &mut dyn Write) -> io::Result<()> {
    let Value::Object(map) = val else {
        return writeln!(writer, "{}", json_text(val, true)?);
    };
    let mut table = Table::new();
    table.load_style(preset());
    table.set_header(["Field", "Value"]);
    for (key, value) in map {
        table.add_row([printable(key).as_ref(), &format_value(value)?]);
    }
    writeln!(writer, "{table}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rendered(val: &Value) -> String {
        let mut buf = Vec::new();
        render(val, &mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn object_becomes_key_value_table() {
        let s = rendered(&json!({"id": "abc", "count": 3, "gone": null}));
        assert!(!rendered(&json!({ "a\u{1b}": "\u{1b}[2J" })).contains('\u{1b}'));
        for expected in ["Field", "Value", "id", "abc", "count", "3", "gone", "-"] {
            assert!(s.contains(expected), "expected '{expected}' in: {s}");
        }
    }

    #[test]
    fn non_object_becomes_json() {
        assert_eq!(rendered(&json!([1])), "[\n  1\n]\n");
    }

    #[test]
    fn no_color_uses_ascii_borders() {
        // SAFETY: no other test in this binary depends on NO_COLOR.
        unsafe { std::env::set_var("NO_COLOR", "1") };
        let s = rendered(&json!({"id": "abc"}));
        unsafe { std::env::remove_var("NO_COLOR") };
        assert!(s.is_ascii(), "expected ASCII borders: {s}");
    }
}
