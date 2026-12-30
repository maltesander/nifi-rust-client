//! Emits `types/*.rs`: the types of all versions, merged by name.
//!
//! A field that some version does not have, or has with another type, becomes
//! `Option<T>`. An inline string enum gets a type of its own next to the struct.

use std::collections::{BTreeMap, BTreeSet};

use crate::emit::common::{InlineEnumMode, extract_inline_enum_variants, field_type_to_rust};
use crate::emit::enums::{EnumVariant, emit_enum};
use crate::emit::types_shared::{self, TypeOwners};
use crate::non_additive_overrides::NonAdditiveOverride;
use crate::parser::{Field, FieldType, TypeDef, TypeKind};
use crate::util::wire_to_pascal;
use crate::version_ranges::VersionRanges;

use super::index::{VersionIndex, with_version_line};

pub(super) fn emit_types(index: &VersionIndex<'_>) -> Vec<(String, String)> {
    let names: BTreeSet<&str> = index
        .specs
        .iter()
        .flat_map(|spec| &spec.all_types)
        .map(|t| t.name.as_str())
        .collect();
    check_enum_names(index, &names);
    TypeOwners::new(index.specs.iter().copied()).emit_files(
        names,
        |name| name,
        |names, _| {
            let mut out = String::from(
                "#![allow(unused_imports)]\n\n\
                 use serde::{Deserialize, Serialize};\n\
                 use super::*;\n\n",
            );
            for name in names {
                emit_type(&mut out, index, name);
            }
            crate::util::format_source(&out)
        },
    )
}

fn field_enum_name(type_name: &str, field: &str) -> String {
    format!("{type_name}{}", wire_to_pascal(field))
}

/// Panics if two enums, or an enum and a type, would get the same name.
fn check_enum_names(index: &VersionIndex<'_>, type_names: &BTreeSet<&str>) {
    let mut owner_of: BTreeMap<String, String> = type_names
        .iter()
        .map(|name| (name.to_string(), format!("type {name}")))
        .collect();
    for ty in index.specs.iter().flat_map(|spec| &spec.all_types) {
        for field in &ty.fields {
            if extract_inline_enum_variants(&field.ty).is_none() {
                continue;
            }
            let name = field_enum_name(&ty.name, &field.rust_name);
            let owner = format!("field {}.{}", ty.name, field.rust_name);
            let first = owner_of
                .entry(name.clone())
                .or_insert_with(|| owner.clone());
            if *first != owner {
                panic!(
                    "nifi-openapi-gen: {first} and {owner} would both be named {name}. \
                     Derive a different enum name in emit/client/types.rs."
                );
            }
        }
    }
}

fn emit_type(out: &mut String, index: &VersionIndex<'_>, name: &str) {
    let ranges = index.ranges_where(|v| index.find_type(v, name).is_some());
    let newest = (0..index.versions.len())
        .rev()
        .find_map(|v| index.find_type(v, name))
        .expect("the name comes from a spec");
    let since = index.type_since(name);
    let doc = with_version_line(newest.doc.clone(), ranges.doc(&index.versions, None));

    match &newest.kind {
        TypeKind::Dto => emit_struct(out, index, newest, since, doc),
        TypeKind::Entity { field, inner } => {
            out.push_str(&index.gate(since));
            types_shared::emit_entity(out, name, field, inner, doc.as_deref());
        }
        TypeKind::StringEnum(_) => {
            let values = |v: usize| match index.find_type(v, name).map(|t| &t.kind) {
                Some(TypeKind::StringEnum(values)) => values.clone(),
                Some(TypeKind::Dto | TypeKind::Entity { .. }) | None => Vec::new(),
            };
            let variants = merge_variants(index, &ranges, values);
            let feature = index.feature(since);
            emit_enum(out, name, doc.as_deref(), &variants, feature.as_deref());
        }
    }
}

fn emit_struct(
    out: &mut String,
    index: &VersionIndex<'_>,
    newest: &TypeDef,
    type_since: usize,
    doc: Option<String>,
) {
    let name = &newest.name;
    // Newest first, so that the newest declaration of a field wins.
    let mut fields: BTreeMap<&str, &Field> = BTreeMap::new();
    for v in (0..index.versions.len()).rev() {
        for field in index.find_type(v, name).iter().flat_map(|t| &t.fields) {
            fields.entry(&field.rust_name).or_insert(field);
        }
    }

    let mut enums = String::new();
    out.push_str(&index.gate(type_since));
    if let Some(doc) = &doc {
        crate::emit::common::emit_doc_comment(out, doc, "");
    }
    out.push_str(&format!(
        "#[derive(Debug, Clone, Default, Deserialize, Serialize)]\n\
         #[serde(rename_all = \"camelCase\")]\n\
         pub struct {name} {{\n"
    ));
    for (field_name, field) in fields {
        let ranges = index.ranges_where(|v| index.find_field(v, name, field_name).is_some());
        let since = index.since(&ranges).max(type_since);
        let replaced_by = index.replacement(|entry| match entry {
            NonAdditiveOverride::FieldRemoved {
                type_name,
                field,
                replaced_by,
                ..
            } if type_name == name && field == field_name => replaced_by.as_deref(),
            _ => None,
        });

        let mode = InlineEnumMode::Extract {
            struct_name: name,
            field_name,
        };
        let rust_type = |field: &Field| field_type_to_rust(&field.ty, name, mode);
        let mut rust_ty = rust_type(field);
        let same_in_all = (0..index.versions.len()).all(|v| {
            index
                .find_field(v, name, field_name)
                .is_some_and(|other| rust_type(other) == rust_ty)
        });
        if !same_in_all && !matches!(field.ty, FieldType::Opt(_)) {
            rust_ty = format!("Option<{rust_ty}>");
        }

        // The struct says it already if both came with the same version.
        let (gate, line) = if since == type_since && ranges.0.len() == 1 {
            let removed = ranges.0[0].removed_in.is_some() || replaced_by.is_some();
            let line = removed.then(|| ranges.doc(&index.versions, replaced_by));
            (String::new(), line.flatten())
        } else {
            let gate = if since == type_since {
                String::new()
            } else {
                index.gate(since)
            };
            (gate, ranges.doc(&index.versions, replaced_by))
        };
        out.push_str(&gate);
        let mut documented = (*field).clone();
        documented.doc = with_version_line(documented.doc, line);
        types_shared::emit_field(out, &documented, &rust_ty, !same_in_all);

        if extract_inline_enum_variants(&field.ty).is_some() {
            let values = |v: usize| {
                index
                    .find_field(v, name, field_name)
                    .and_then(|f| extract_inline_enum_variants(&f.ty))
                    .unwrap_or_default()
            };
            emit_enum(
                &mut enums,
                &field_enum_name(name, field_name),
                Some(&match &field.doc {
                    Some(doc) => format!("Values of [`{name}::{field_name}`].\n\n{doc}"),
                    None => format!("Values of [`{name}::{field_name}`]."),
                }),
                &merge_variants(index, &ranges, values),
                index.feature(since).as_deref(),
            );
            // The struct derives `Default`. Like a required `String`, the enum of a
            // required field starts out empty.
            let enum_name = field_enum_name(name, field_name);
            if rust_ty == enum_name {
                enums.push_str(&format!(
                    "impl Default for {enum_name} {{\n    \
                     /// The empty string, which is no valid value.\n    \
                     fn default() -> Self {{ Self::Unknown(String::new()) }}\n}}\n\n"
                ));
            }
        }
    }
    out.push_str("}\n\n");
    out.push_str(&enums);
}

/// The values of all versions, where `values` returns those of the version at the
/// given position. They are in alphabetical order. A value is documented if
/// it does not exist in the same versions as the enum itself.
fn merge_variants(
    index: &VersionIndex<'_>,
    enum_ranges: &VersionRanges,
    values: impl Fn(usize) -> Vec<String>,
) -> Vec<EnumVariant> {
    let by_version: Vec<Vec<String>> = (0..index.versions.len()).map(values).collect();
    let all: BTreeSet<String> = by_version.iter().flatten().cloned().collect();
    all.into_iter()
        .map(|wire| {
            let ranges = index.ranges_where(|v| by_version[v].contains(&wire));
            let doc = (ranges != *enum_ranges)
                .then(|| ranges.doc(&index.versions, None))
                .flatten();
            EnumVariant { wire, doc }
        })
        .collect()
}
