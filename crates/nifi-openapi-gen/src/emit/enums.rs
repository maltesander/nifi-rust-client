//! Emits string enums. Every enum keeps values it does not know, so that a
//! response of a newer NiFi never fails because of one new value.

use crate::emit::common::emit_doc_comment;
use crate::util::wire_to_pascal;

/// One known value of an enum.
pub(crate) struct EnumVariant {
    pub wire: String,
    pub doc: Option<String>,
}

/// Name of the variant that holds unknown values.
const UNKNOWN: &str = "Unknown";

/// Emit an enum with its conversions. `feature` gates the type and every impl.
pub(crate) fn emit_enum(
    out: &mut String,
    name: &str,
    doc: Option<&str>,
    variants: &[EnumVariant],
    feature: Option<&str>,
) {
    let known: Vec<(String, &EnumVariant)> = variants
        .iter()
        .map(|v| (wire_to_pascal(&v.wire), v))
        .collect();
    if known.iter().any(|(ident, _)| ident == UNKNOWN) {
        panic!(
            "{name} has a value named {UNKNOWN}, which is the name of the variant for \
             unrecognized values. Give one of them another name in emit/enums.rs."
        );
    }
    let gate = feature.map_or(String::new(), |f| format!("#[cfg(feature = \"{f}\")]\n"));

    if let Some(doc) = doc {
        emit_doc_comment(out, doc, "");
    }
    out.push_str(&gate);
    out.push_str(&format!(
        "#[non_exhaustive]\n\
         #[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]\n\
         #[serde(from = \"String\", into = \"String\")]\n\
         pub enum {name} {{\n"
    ));
    for (ident, variant) in &known {
        if let Some(doc) = &variant.doc {
            emit_doc_comment(out, doc, "    ");
        }
        out.push_str(&format!("    {ident},\n"));
    }
    out.push_str(&format!(
        "    /// A value that this version of the client does not know.\n    {UNKNOWN}(String),\n}}\n\n"
    ));

    let to_wire: String = known
        .iter()
        .map(|(ident, v)| format!("Self::{ident} => \"{}\",\n", v.wire))
        .collect();
    let from_wire: String = known
        .iter()
        .map(|(ident, v)| format!("\"{}\" => Self::{ident},\n", v.wire))
        .collect();
    out.push_str(&format!(
        "{gate}impl {name} {{\n\
         /// The value as NiFi writes it.\n\
         pub fn as_str(&self) -> &str {{ match self {{ {to_wire} Self::{UNKNOWN}(value) => value, }} }}\n\
         }}\n\n\
         {gate}impl std::fmt::Display for {name} {{\n\
         fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{ f.write_str(self.as_str()) }}\n\
         }}\n\n\
         {gate}impl From<&str> for {name} {{\n\
         fn from(value: &str) -> Self {{ match value {{ {from_wire} other => Self::{UNKNOWN}(other.to_string()), }} }}\n\
         }}\n\n\
         {gate}impl From<String> for {name} {{\n\
         fn from(value: String) -> Self {{ Self::from(value.as_str()) }}\n\
         }}\n\n\
         {gate}impl From<{name}> for String {{\n\
         fn from(value: {name}) -> Self {{ value.as_str().to_string() }}\n\
         }}\n\n"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant(wire: &str, doc: Option<&str>) -> EnumVariant {
        EnumVariant {
            wire: wire.to_string(),
            doc: doc.map(String::from),
        }
    }

    fn emit(variants: &[EnumVariant], feature: Option<&str>) -> String {
        let mut out = String::new();
        emit_enum(
            &mut out,
            "FooState",
            Some("State of foo."),
            variants,
            feature,
        );
        crate::util::format_source(&out)
    }

    #[test]
    fn emits_known_and_unknown_variants() {
        let out = emit(
            &[variant("RUNNING", None), variant("NOT_READY", None)],
            None,
        );
        for expected in [
            "/// State of foo.\n#[non_exhaustive]\n",
            "#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]\n\
             #[serde(from = \"String\", into = \"String\")]\n\
             pub enum FooState {\n    Running,\n    NotReady,\n",
            "    /// A value that this version of the client does not know.\n    Unknown(String),\n}",
            "pub fn as_str(&self) -> &str",
            "Self::NotReady => \"NOT_READY\"",
            "Self::Unknown(value) => value",
            "impl std::fmt::Display for FooState",
            "impl From<&str> for FooState",
            "\"NOT_READY\" => Self::NotReady",
            "impl From<String> for FooState",
            "impl From<FooState> for String",
        ] {
            assert!(out.contains(expected), "missing {expected:?} in:\n{out}");
        }
        assert!(!out.contains("Copy") && !out.contains("Default") && !out.contains("cfg"));
    }

    #[test]
    fn gates_type_and_impls() {
        let out = emit(&[variant("RUNNING", None)], Some("nifi-2-9-0"));
        let items = out.matches("\nimpl").count() + out.matches("\npub enum").count();
        assert_eq!(items, 6, "{out}");
        assert_eq!(
            out.matches("#[cfg(feature = \"nifi-2-9-0\")]\n").count(),
            items,
            "{out}"
        );
    }

    #[test]
    fn documents_newer_variants() {
        let out = emit(&[variant("AUTO", Some("Since NiFi 2.13.0."))], None);
        assert!(
            out.contains("{\n    /// Since NiFi 2.13.0.\n    Auto,\n"),
            "{out}"
        );
    }

    #[test]
    #[should_panic(expected = "FooState has a value named Unknown")]
    fn stops_on_wire_value_unknown() {
        emit(&[variant("UNKNOWN", None)], None);
    }
}
