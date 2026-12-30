use std::borrow::Cow;
use std::io::{self, IsTerminal, Write};

use serde::Serialize;
use serde_json::Value;

use crate::error::CliError;
use crate::table;

/// Output format selected with `--output`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OutputFormat {
    Auto,
    Json,
    JsonCompact,
    Yaml,
    Raw,
}

impl OutputFormat {
    /// Replace `Auto` with a table on a terminal and with JSON otherwise.
    pub fn resolve(self) -> ResolvedFormat {
        match self {
            Self::Auto if io::stdout().is_terminal() => ResolvedFormat::Table,
            Self::Auto | Self::Json => ResolvedFormat::Json,
            Self::JsonCompact | Self::Raw => ResolvedFormat::JsonCompact,
            Self::Yaml => ResolvedFormat::Yaml,
        }
    }
}

/// The format to render. `Table` is only reachable through `Auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedFormat {
    Json,
    JsonCompact,
    Yaml,
    Table,
}

/// The result of a command.
#[derive(Debug)]
pub enum CliOutput {
    /// A JSON value, rendered in the selected format.
    Single(Value),
    /// Plain text. Printed as is, whatever the format.
    Text(String),
    /// Binary content. Written unmodified, whatever the format.
    Bytes(Vec<u8>),
    /// No output.
    Empty,
}

impl CliOutput {
    pub fn from_entity<T: Serialize>(entity: &T) -> Result<Self, CliError> {
        serde_json::to_value(entity)
            .map(Self::Single)
            .map_err(|e| CliError::User(format!("serialization error: {e}")))
    }
}

/// Replace control characters, except line breaks and tabs.
///
/// Text from the server may contain escape sequences that would control the
/// user's terminal.
pub fn printable(text: &str) -> Cow<'_, str> {
    let unsafe_char = |c: char| c.is_control() && c != '\n' && c != '\t';
    if text.contains(unsafe_char) {
        Cow::Owned(text.replace(unsafe_char, "\u{fffd}"))
    } else {
        Cow::Borrowed(text)
    }
}

/// `value` as JSON text without raw control characters.
///
/// JSON itself allows U+007F to U+009F, but some terminals act on them. They can
/// only be inside of strings, where the escaped form means the same.
pub fn json_text(value: &Value, pretty: bool) -> io::Result<String> {
    let text = if pretty {
        serde_json::to_string_pretty(value)?
    } else {
        serde_json::to_string(value)?
    };
    let raw = |c: char| ('\u{7f}'..='\u{9f}').contains(&c);
    if !text.contains(raw) {
        return Ok(text);
    }
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if raw(c) {
            escaped.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            escaped.push(c);
        }
    }
    Ok(escaped)
}

/// Write `output` to `writer`.
pub fn render(
    output: &CliOutput,
    format: ResolvedFormat,
    writer: &mut dyn Write,
) -> io::Result<()> {
    let value = match output {
        CliOutput::Empty => return Ok(()),
        CliOutput::Bytes(bytes) => {
            writer.write_all(bytes)?;
            return writer.flush();
        }
        CliOutput::Text(text) if text.ends_with('\n') => return write!(writer, "{text}"),
        CliOutput::Text(text) => return writeln!(writer, "{text}"),
        CliOutput::Single(value) => value,
    };
    match format {
        ResolvedFormat::Json => writeln!(writer, "{}", json_text(value, true)?),
        ResolvedFormat::JsonCompact => writeln!(writer, "{}", json_text(value, false)?),
        ResolvedFormat::Yaml => {
            let s = serde_norway::to_string(value).map_err(io::Error::other)?;
            write!(writer, "{s}")
        }
        ResolvedFormat::Table => table::render(value, writer),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rendered(output: &CliOutput, format: ResolvedFormat) -> Vec<u8> {
        let mut buf = Vec::new();
        render(output, format, &mut buf).unwrap();
        buf
    }

    #[test]
    fn json_is_pretty_and_json_compact_is_one_line() {
        let output = CliOutput::Single(json!({ "id": "abc" }));
        assert_eq!(
            rendered(&output, ResolvedFormat::Json),
            b"{\n  \"id\": \"abc\"\n}\n"
        );
        assert_eq!(
            rendered(&output, ResolvedFormat::JsonCompact),
            b"{\"id\":\"abc\"}\n"
        );
        assert_eq!(rendered(&output, ResolvedFormat::Yaml), b"id: abc\n");
    }

    /// U+009B starts an escape sequence like ESC does, and JSON allows it.
    #[test]
    fn json_escapes_control_characters() {
        let value = json!({ "a": ["x\u{9b}2J\u{7f}\u{1b}é\n"] });
        for format in [
            ResolvedFormat::Json,
            ResolvedFormat::JsonCompact,
            ResolvedFormat::Table,
        ] {
            let text = String::from_utf8(rendered(&CliOutput::Single(value.clone()), format));
            let text = text.unwrap();
            assert!(!text.contains(['\u{9b}', '\u{7f}', '\u{1b}']), "{text:?}");
            assert!(text.contains("\\u009b2J\\u007f\\u001bé\\n"), "{text:?}");
        }
        let json = rendered(&CliOutput::Single(value.clone()), ResolvedFormat::Json);
        assert_eq!(serde_json::from_slice::<Value>(&json).unwrap(), value);
    }

    #[test]
    fn text_and_bytes_ignore_the_format() {
        for format in [ResolvedFormat::Json, ResolvedFormat::Yaml] {
            let text = |s: &str| rendered(&CliOutput::Text(s.to_string()), format);
            assert_eq!(text("a \"b\""), b"a \"b\"\n");
            assert_eq!(text("line\n"), b"line\n");
            let bytes = vec![0, 255, b'\n', b'\r'];
            assert_eq!(rendered(&CliOutput::Bytes(bytes.clone()), format), bytes);
        }
    }

    #[test]
    fn empty_produces_nothing() {
        assert!(rendered(&CliOutput::Empty, ResolvedFormat::Json).is_empty());
    }
}
