//! URL helpers for generated code and `Debug` output.
//!
//! Path parameters are arbitrary strings and may come from untrusted input. The
//! generated code encodes each one, so a `/` or `?` in the value cannot change
//! the URL. Encoding cannot neutralize `.` and `..`, because URL parsers also
//! resolve their encoded forms, so [`has_dot_segment`] is checked before sending.

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

/// Bytes to encode inside a path segment: everything the client's or the
/// server's URL parser could treat as a delimiter, plus other unsafe bytes.
const PATH_SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b';')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'`')
    .add(b'{')
    .add(b'}');

/// Percent-encode an arbitrary string for safe use as a single URL
/// path segment. Used by emitter-generated code to substitute
/// path-param values into endpoint paths.
pub fn encode_path_segment(s: &str) -> String {
    utf8_percent_encode(s, PATH_SEGMENT).to_string()
}

/// Percent-encode a value that legitimately contains `/` separators, such as the
/// NiFi policy resource `process-groups/root`.
///
/// Slashes are kept. Everything else is encoded per segment as in
/// [`encode_path_segment`]. The generator uses this for path parameters whose
/// OpenAPI `pattern` permits slashes.
pub fn encode_path_multi_segment(s: &str) -> String {
    s.split('/')
        .map(encode_path_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// True if `path` has a `.` or `..` segment, which would be resolved and change
/// the endpoint that is called.
pub(crate) fn has_dot_segment(path: &str) -> bool {
    path.split('/').any(|segment| matches!(segment, "." | ".."))
}

/// Formats a URL with its password masked.
pub(crate) struct Redacted<'a>(pub(crate) &'a url::Url);

impl std::fmt::Debug for Redacted<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut url = self.0.clone();
        if url.password().is_some() && url.set_password(Some("REDACTED")).is_err() {
            return f.write_str("[REDACTED]");
        }
        write!(f, "{:?}", url.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_slash_question_hash() {
        assert_eq!(encode_path_segment("a/b"), "a%2Fb");
        assert_eq!(encode_path_segment("a?b"), "a%3Fb");
        assert_eq!(encode_path_segment("a#b"), "a%23b");
        // Servers may cut a segment at `;`, which would turn `..;x` into `..`.
        assert_eq!(encode_path_segment("..;x"), "..%3Bx");
    }

    #[test]
    fn leaves_uuid_untouched() {
        let uuid = "8f3b2d1c-4a5e-4f6a-9b8c-1d2e3f4a5b6c";
        assert_eq!(encode_path_segment(uuid), uuid);
    }

    #[test]
    fn encodes_space_and_unicode() {
        assert_eq!(encode_path_segment("hello world"), "hello%20world");
        assert_eq!(encode_path_segment("café"), "caf%C3%A9");
    }

    #[test]
    fn path_traversal_is_encoded_or_detected() {
        assert_eq!(encode_path_segment("../etc/passwd"), "..%2Fetc%2Fpasswd");
        assert!(!has_dot_segment("/processors/..%2Fetc%2Fpasswd/state"));
        assert!(has_dot_segment("/processors/.."));
        assert!(has_dot_segment("/processors/./state"));
        assert!(!has_dot_segment("/processors/a..b/..."));
    }

    #[test]
    fn multi_segment_preserves_slashes() {
        // NiFi policy resources are genuinely multi-segment paths.
        assert_eq!(
            encode_path_multi_segment("process-groups/root"),
            "process-groups/root"
        );
        assert_eq!(
            encode_path_multi_segment("processors/8f3b2d1c-4a5e-4f6a-9b8c-1d2e3f4a5b6c"),
            "processors/8f3b2d1c-4a5e-4f6a-9b8c-1d2e3f4a5b6c"
        );
    }

    #[test]
    fn multi_segment_still_encodes_within_segments() {
        // Slashes stay structural, but query/fragment injection inside a
        // segment is still neutralized.
        assert_eq!(encode_path_multi_segment("a?b/c#d"), "a%3Fb/c%23d");
        assert_eq!(encode_path_multi_segment("a b/c d"), "a%20b/c%20d");
    }
}
