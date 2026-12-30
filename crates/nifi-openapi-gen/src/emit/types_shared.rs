//! Helpers shared by the static (`emit::types`) and dynamic
//! (`emit::dynamic::types`) type emitters.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::emit::common::emit_doc_comment;
use crate::parser::{ApiSpec, Field, TagGroup};
use crate::util::{escape_keyword, wire_to_pascal};

/// Names of the types that a tag's endpoints refer to directly: request and
/// response types and the enums of query params.
pub(crate) fn types_referenced_by_tag(tag: &TagGroup) -> HashSet<String> {
    tag.endpoints
        .iter()
        .flat_map(|ep| {
            [&ep.request_type, &ep.response_type, &ep.response_inner]
                .into_iter()
                .chain(ep.query_params.iter().map(|qp| &qp.enum_type_name))
                .flatten()
                .cloned()
        })
        .collect()
}

/// Which tag file each type belongs to.
pub(crate) struct TypeOwners(HashMap<String, HashSet<String>>);

impl TypeOwners {
    pub(crate) fn new<'a>(specs: impl IntoIterator<Item = &'a ApiSpec>) -> Self {
        let mut tags_by_type: HashMap<String, HashSet<String>> = HashMap::new();
        for tag in specs.into_iter().flat_map(|spec| &spec.tags) {
            for type_name in types_referenced_by_tag(tag) {
                tags_by_type
                    .entry(type_name)
                    .or_default()
                    .insert(tag.module_name.clone());
            }
        }
        Self(tags_by_type)
    }

    /// The module of the only tag that refers to the type. `None` if no tag or
    /// several tags do, in which case the type belongs in `common.rs`.
    pub(crate) fn tag_of(&self, type_name: &str) -> Option<&str> {
        let mut tags = self.0.get(type_name)?.iter();
        match (tags.next(), tags.next()) {
            (Some(tag), None) => Some(tag),
            _ => None,
        }
    }

    /// Group types into files and render each one with `emit_file`, which gets
    /// the types and the tag (`None` for `common.rs`). Also adds `mod.rs`.
    pub(crate) fn emit_files<T>(
        &self,
        types: impl IntoIterator<Item = T>,
        name_of: impl Fn(&T) -> &str,
        emit_file: impl Fn(&[T], Option<&str>) -> String,
    ) -> Vec<(String, String)> {
        let mut common: Vec<T> = Vec::new();
        let mut by_tag: BTreeMap<&str, Vec<T>> = BTreeMap::new();
        for ty in types {
            match self.tag_of(name_of(&ty)) {
                Some(tag) => by_tag.entry(tag).or_default().push(ty),
                None => common.push(ty),
            }
        }

        let mut files = vec![("common.rs".to_string(), emit_file(&common, None))];
        for (tag, types) in &by_tag {
            files.push((format!("{tag}.rs"), emit_file(types, Some(tag))));
        }
        let tags: Vec<&str> = by_tag.into_keys().collect();
        files.push(("mod.rs".to_string(), emit_mod_rs(&tags)));
        files
    }
}

/// Emit `types/mod.rs`, which re-exports the types of all files.
fn emit_mod_rs(tag_names: &[&str]) -> String {
    let mut out = String::new();
    // A file is empty if a feature gates all of its types.
    out.push_str("#![allow(unused_imports)]\n\npub mod common;\n");
    for tag_name in tag_names {
        out.push_str(&format!("pub mod {tag_name};\n"));
    }
    out.push_str("\npub use common::*;\n");
    for tag_name in tag_names {
        out.push_str(&format!("pub use {tag_name}::*;\n"));
    }
    crate::util::format_source(&out)
}

/// Emit a struct field with its docs and serde attributes. `default` adds
/// `#[serde(default)]`.
pub(crate) fn emit_field(out: &mut String, field: &Field, rust_ty: &str, default: bool) {
    const READ_ONLY: &str = "Read-only, set by NiFi.";
    match (&field.doc, field.read_only) {
        (Some(doc), true) => {
            let doc = doc.trim_end();
            let stop = if doc.ends_with('.') { "" } else { "." };
            emit_doc_comment(out, &format!("{doc}{stop} {READ_ONLY}"), "    ");
        }
        (Some(doc), false) => emit_doc_comment(out, doc, "    "),
        (None, true) => emit_doc_comment(out, READ_ONLY, "    "),
        (None, false) => {}
    }

    let ident = escape_keyword(&field.rust_name);
    let mut attrs: Vec<String> = Vec::new();
    if ident != field.rust_name || serde_camel_case(&ident) != field.serde_name {
        attrs.push(format!("rename = \"{}\"", field.serde_name));
    }
    if default {
        attrs.push("default".to_string());
    }
    if rust_ty.starts_with("Option<") {
        attrs.push("skip_serializing_if = \"Option::is_none\"".to_string());
    }
    if !attrs.is_empty() {
        out.push_str(&format!("    #[serde({})]\n", attrs.join(", ")));
    }
    out.push_str(&format!("    pub {ident}: {rust_ty},\n"));
}

/// The name serde gives a field under `rename_all = "camelCase"`.
fn serde_camel_case(ident: &str) -> String {
    let mut out = String::new();
    let mut upper_next = false;
    for ch in ident.chars() {
        if ch == '_' {
            upper_next = !out.is_empty();
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

/// Emit a struct that wraps a single DTO, such as `{ "about": { .. } }`. The field
/// is optional because NiFi leaves it out of some replies.
pub(crate) fn emit_entity(
    out: &mut String,
    name: &str,
    field: &str,
    inner: &str,
    doc: Option<&str>,
) {
    if let Some(doc) = doc {
        emit_doc_comment(out, doc, "");
    }
    out.push_str(&format!(
        "#[derive(Debug, Clone, Default, Deserialize, Serialize)]\n\
         #[serde(rename_all = \"camelCase\")]\n\
         pub struct {name} {{\n    \
             #[serde(skip_serializing_if = \"Option::is_none\")]\n    \
             pub {}: Option<{inner}>,\n\
         }}\n\n",
        escape_keyword(field)
    ));
}

/// Enum variants with a serde rename to the wire value.
pub(crate) fn emit_serde_variants<'a>(
    out: &mut String,
    variants: impl IntoIterator<Item = &'a String>,
) {
    for wire in variants {
        out.push_str(&format!(
            "    #[serde(rename = \"{wire}\")]\n    {},\n",
            wire_to_pascal(wire)
        ));
    }
}

/// An `as_str` method that returns the wire value of an enum variant.
pub(crate) fn emit_as_str<'a>(out: &mut String, variants: impl IntoIterator<Item = &'a String>) {
    out.push_str("    /// Wire value of this variant.\n");
    out.push_str("    pub fn as_str(&self) -> &'static str {\n");
    emit_wire_value_match(out, variants);
    out.push_str("    }\n");
}

/// A `Display` impl that writes the wire value of an enum variant.
pub(crate) fn emit_display<'a>(
    out: &mut String,
    name: &str,
    variants: impl IntoIterator<Item = &'a String>,
) {
    out.push_str(&format!("impl std::fmt::Display for {name} {{\n"));
    out.push_str("    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n");
    out.push_str("        f.write_str(");
    emit_wire_value_match(out, variants);
    out.push_str(")\n    }\n}\n\n");
}

fn emit_wire_value_match<'a>(out: &mut String, variants: impl IntoIterator<Item = &'a String>) {
    out.push_str("        match self {\n");
    for wire in variants {
        out.push_str(&format!(
            "            Self::{} => \"{wire}\",\n",
            wire_to_pascal(wire)
        ));
    }
    out.push_str("        }\n");
}
