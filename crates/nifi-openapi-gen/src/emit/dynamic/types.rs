//! Emits `dynamic/types/*.rs`: one set of types that covers every bundled NiFi
//! version. A field that some version does not have, or has with another type,
//! becomes `Option<T>`. An inline string enum stays a `String` field and gets a
//! helper enum next to its DTO.

use std::collections::{BTreeMap, BTreeSet};

use crate::canonical::CanonicalSpec;
use crate::emit::common::{
    InlineEnumMode, emit_doc_comment, extract_inline_enum_variants, field_type_to_rust,
};
use crate::emit::types_shared::{self, TypeOwners};
use crate::parser::{ApiSpec, Field, FieldType, TypeKind};
use crate::util::wire_to_pascal;

/// A type merged over all versions.
enum MergedType {
    Dto {
        /// All fields of all versions by Rust name.
        fields: BTreeMap<String, MergedField>,
        /// Doc comment from the newest version that has the type.
        doc: Option<String>,
    },
    Entity {
        field: String,
        inner: String,
        doc: Option<String>,
    },
    StringEnum {
        variants: BTreeSet<String>,
    },
}

struct MergedField {
    /// The field as the newest version declares it.
    newest: Field,
    /// Number of versions that declare the field with this type.
    versions: usize,
}

/// Helper enum for a DTO field that is an inline string enum. The field itself is
/// `Option<String>`, so that values from newer servers still deserialize.
pub(super) struct InlineEnumHelper {
    pub(super) parent_dto: String,
    pub(super) parent_field: String,
    pub(super) field_doc: Option<String>,
    /// Tag file of the helper, or `None` for `common.rs`.
    pub(super) owner_tag: Option<String>,
    /// Variants of all versions.
    pub(super) variants: BTreeSet<String>,
}

/// Insert a helper or add its variants to the existing one. Panics when two DTOs
/// would produce the same helper name.
fn merge_inline_enum(
    inline_enums: &mut BTreeMap<String, InlineEnumHelper>,
    name: String,
    helper: InlineEnumHelper,
) {
    match inline_enums.get_mut(&name) {
        Some(existing) if existing.parent_dto != helper.parent_dto => {
            panic!(
                "nifi-openapi-gen: inline-enum helper name collision\n  \
                 helper: {name}\n  \
                 parents: [{}.{} (tag={:?}), {}.{} (tag={:?})]\n\
                 There is no override table for DTO fields yet. Add one, or derive \
                 a different helper name in emit/dynamic/types.rs.",
                existing.parent_dto,
                existing.parent_field,
                existing.owner_tag,
                helper.parent_dto,
                helper.parent_field,
                helper.owner_tag,
            );
        }
        Some(existing) => existing.variants.extend(helper.variants),
        None => {
            inline_enums.insert(name, helper);
        }
    }
}

/// Merge the type definitions of all versions and emit one file per tag.
///
/// Returns `(filename, content)` pairs for `$OUT_DIR/dynamic/types/`:
/// - `"mod.rs"`: module declarations and glob re-exports
/// - `"common.rs"`: types that no tag or several tags refer to
/// - `"<tag>.rs"`: types that only this tag refers to
pub fn emit_types(canonical: &CanonicalSpec) -> Vec<(String, String)> {
    emit_types_from_specs(&canonical.specs_oldest_first())
}

/// `specs` must be ordered oldest first.
fn emit_types_from_specs(specs: &[(&str, &ApiSpec)]) -> Vec<(String, String)> {
    let owners = TypeOwners::new(specs.iter().map(|(_, spec)| *spec));
    let (merged, inline_enums) = merge_all_types(specs, &owners);
    owners.emit_files(
        &merged,
        |(name, _)| name.as_str(),
        |types, tag| emit_type_file(types, &inline_enums, tag, specs.len()),
    )
}

fn emit_type_file(
    types: &[(&String, &MergedType)],
    inline_enums: &BTreeMap<String, InlineEnumHelper>,
    tag: Option<&str>,
    num_versions: usize,
) -> String {
    let mut out = String::new();
    match tag {
        Some(tag) => out.push_str(&format!(
            "//! Generated dynamic types for the `{tag}` API tag.\n"
        )),
        None => {
            out.push_str("//! Generated dynamic types that no API tag or several tags refer to.\n")
        }
    }
    out.push_str("#![allow(dead_code, private_interfaces, unused_imports)]\n\n");
    out.push_str("use serde::{Deserialize, Serialize};\n");
    out.push_str("use super::*;\n\n");

    for (name, merged) in types {
        emit_merged_type(&mut out, name, merged, num_versions);
    }
    for (name, helper) in inline_enums {
        if helper.owner_tag.as_deref() == tag {
            emit_inline_enum_helper(&mut out, name, helper);
        }
    }
    crate::util::format_source(&out)
}

pub(super) fn emit_inline_enum_helper(out: &mut String, name: &str, helper: &InlineEnumHelper) {
    out.push_str(&format!(
        "/// Wire values for `{}::{}`.\n\
         ///\n\
         /// The field itself is `Option<String>`, so that values unknown to this\n\
         /// client still deserialize. Convert with [`Self::as_str`] and\n\
         /// [`Self::from_wire`].\n",
        helper.parent_dto, helper.parent_field
    ));
    if let Some(doc) = &helper.field_doc {
        out.push_str("///\n");
        emit_doc_comment(out, doc, "");
    }

    out.push_str("#[non_exhaustive]\n");
    out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]\n");
    out.push_str(&format!("pub enum {name} {{\n"));
    for wire in &helper.variants {
        out.push_str(&format!("    {},\n", wire_to_pascal(wire)));
    }
    out.push_str("}\n\n");

    out.push_str(&format!("impl {name} {{\n"));
    types_shared::emit_as_str(out, &helper.variants);
    out.push_str("\n    /// Parse a wire value. Returns `None` for values that no supported\n");
    out.push_str("    /// NiFi version declares.\n");
    out.push_str("    pub fn from_wire(s: &str) -> Option<Self> {\n");
    out.push_str("        match s {\n");
    for wire in &helper.variants {
        out.push_str(&format!(
            "            \"{wire}\" => Some(Self::{}),\n",
            wire_to_pascal(wire)
        ));
    }
    out.push_str("            _ => None,\n");
    out.push_str("        }\n    }\n}\n\n");

    out.push_str(&format!(
        "impl std::fmt::Display for {name} {{\n    \
             fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{\n        \
                 f.write_str(self.as_str())\n    \
             }}\n\
         }}\n\n\
         impl From<{name}> for String {{\n    \
             fn from(v: {name}) -> String {{\n        \
                 v.as_str().to_string()\n    \
             }}\n\
         }}\n\n"
    ));
}

fn emit_merged_type(out: &mut String, name: &str, merged: &MergedType, num_versions: usize) {
    match merged {
        MergedType::Dto { fields, doc } => {
            if let Some(doc) = doc {
                emit_doc_comment(out, doc, "");
            }
            out.push_str("#[non_exhaustive]\n");
            out.push_str("#[derive(Debug, Clone, Default, Deserialize, Serialize)]\n");
            out.push_str("#[serde(rename_all = \"camelCase\")]\n");
            out.push_str(&format!("pub struct {name} {{\n"));
            for MergedField { newest, versions } in fields.values() {
                let in_every_version = *versions == num_versions;
                let mut rust_ty = field_type_to_rust(&newest.ty, name, InlineEnumMode::AsString);
                if !in_every_version && !matches!(newest.ty, FieldType::Opt(_)) {
                    rust_ty = format!("Option<{rust_ty}>");
                }
                types_shared::emit_field(out, newest, &rust_ty, !in_every_version);
            }
            out.push_str("}\n\n");
        }
        MergedType::Entity { field, inner, doc } => {
            types_shared::emit_entity(out, name, field, inner, doc.as_deref());
        }
        MergedType::StringEnum { variants } => {
            out.push_str("#[non_exhaustive]\n");
            out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]\n");
            out.push_str(&format!("pub enum {name} {{\n"));
            types_shared::emit_serde_variants(out, variants);
            out.push_str("}\n\n");
            types_shared::emit_display(out, name, variants);
        }
    }
}

fn merge_all_types(
    specs: &[(&str, &ApiSpec)],
    owners: &TypeOwners,
) -> (
    BTreeMap<String, MergedType>,
    BTreeMap<String, InlineEnumHelper>,
) {
    let mut merged: BTreeMap<String, MergedType> = BTreeMap::new();
    let mut inline_enums: BTreeMap<String, InlineEnumHelper> = BTreeMap::new();

    // Newest first, so that the first definition seen (and its docs) wins. A type
    // that changes its kind between versions is reported by the non-additive
    // detector, so the mismatch is ignored here.
    for (_version, spec) in specs.iter().rev() {
        for td in &spec.all_types {
            let entry = merged.entry(td.name.clone());
            match &td.kind {
                TypeKind::Dto => {
                    let merged_type = entry.or_insert_with(|| MergedType::Dto {
                        fields: BTreeMap::new(),
                        doc: td.doc.clone(),
                    });
                    if let MergedType::Dto { fields, .. } = merged_type {
                        for field in &td.fields {
                            merge_field(fields, &td.name, field);
                        }
                    }
                    for field in &td.fields {
                        let Some(variants) = extract_inline_enum_variants(&field.ty) else {
                            continue;
                        };
                        merge_inline_enum(
                            &mut inline_enums,
                            format!("{}{}", td.name, wire_to_pascal(&field.rust_name)),
                            InlineEnumHelper {
                                parent_dto: td.name.clone(),
                                parent_field: field.rust_name.clone(),
                                field_doc: field.doc.clone(),
                                owner_tag: owners.tag_of(&td.name).map(str::to_string),
                                variants: variants.into_iter().collect(),
                            },
                        );
                    }
                }
                TypeKind::Entity { field, inner } => {
                    entry.or_insert_with(|| MergedType::Entity {
                        field: field.clone(),
                        inner: inner.clone(),
                        doc: td.doc.clone(),
                    });
                }
                TypeKind::StringEnum(variants) => {
                    let merged_type = entry.or_insert_with(|| MergedType::StringEnum {
                        variants: BTreeSet::new(),
                    });
                    if let MergedType::StringEnum { variants: all } = merged_type {
                        all.extend(variants.iter().cloned());
                    }
                }
            }
        }
    }
    (merged, inline_enums)
}

fn merge_field(fields: &mut BTreeMap<String, MergedField>, type_name: &str, field: &Field) {
    let merged = fields
        .entry(field.rust_name.clone())
        .or_insert_with(|| MergedField {
            newest: field.clone(),
            versions: 0,
        });
    let rust_ty = |f: &Field| field_type_to_rust(&f.ty, type_name, InlineEnumMode::AsString);
    if rust_ty(field) == rust_ty(&merged.newest) {
        merged.versions += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::canonicalize;
    use crate::parser::{
        ApiSpec, Endpoint, Field, FieldType, HttpMethod, TagGroup, TypeDef, TypeKind,
    };

    fn make_spec(types: Vec<TypeDef>) -> ApiSpec {
        ApiSpec {
            tags: vec![],
            all_types: types,
        }
    }

    fn make_spec_with_tags(types: Vec<TypeDef>, tags: Vec<TagGroup>) -> ApiSpec {
        ApiSpec {
            tags,
            all_types: types,
        }
    }

    fn make_tag(module_name: &str, response_types: Vec<&str>) -> TagGroup {
        let endpoints = response_types
            .into_iter()
            .map(|t| Endpoint {
                fn_name: format!("get_{t}"),
                raw_operation_id: String::new(),
                path: format!("/{t}"),
                method: HttpMethod::Get,
                doc: None,
                description: None,
                path_params: vec![],
                query_params: vec![],
                header_params: vec![],
                request_type: None,
                body_kind: None,
                body_doc: None,
                multipart_fields: Vec::new(),
                response_type: Some(t.to_string()),
                response_inner: None,
                response_field: None,
                response_kind: crate::content_type::ResponseBodyKind::Json {
                    schema_ref: t.to_string(),
                },
                success_responses: vec![],
                error_responses: vec![],
                security: None,
            })
            .collect();
        TagGroup {
            tag: module_name.to_string(),
            struct_name: format!("{}Api", module_name),
            module_name: module_name.to_string(),
            accessor_fn: format!("{module_name}_api"),
            types: vec![],
            endpoints,
        }
    }

    fn make_field(name: &str, ty: FieldType) -> Field {
        Field {
            rust_name: name.to_string(),
            serde_name: name.to_string(),
            ty,
            doc: None,
            read_only: false,
            deprecated: false,
        }
    }

    /// Concatenate all file contents from emit_types_from_specs output.
    fn all_content(files: &[(String, String)]) -> String {
        files
            .iter()
            .map(|(_, c)| c.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_merge_identical_types() {
        let td = TypeDef {
            name: "AboutDto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![
                make_field("title", FieldType::Opt(Box::new(FieldType::Str))),
                make_field("version", FieldType::Opt(Box::new(FieldType::Str))),
            ],
            doc: None,
        };
        let spec_a = make_spec(vec![td.clone()]);
        let spec_b = make_spec(vec![td]);
        let files = emit_types_from_specs(&[("2.7.2", &spec_a), ("2.8.0", &spec_b)]);
        let output = all_content(&files);
        assert!(output.contains("pub struct AboutDto"));
        assert!(output.contains("pub title: Option<String>"));
        assert!(output.contains("pub version: Option<String>"));
    }

    #[test]
    fn test_merge_union_adds_new_field() {
        let td_old = TypeDef {
            name: "ProcessorDto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![make_field("name", FieldType::Opt(Box::new(FieldType::Str)))],
            doc: None,
        };
        let td_new = TypeDef {
            name: "ProcessorDto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![
                make_field("name", FieldType::Opt(Box::new(FieldType::Str))),
                make_field("new_field", FieldType::Opt(Box::new(FieldType::Bool))),
            ],
            doc: None,
        };
        let spec_a = make_spec(vec![td_old]);
        let spec_b = make_spec(vec![td_new]);
        let files = emit_types_from_specs(&[("2.7.2", &spec_a), ("2.8.0", &spec_b)]);
        let output = all_content(&files);
        assert!(output.contains("pub struct ProcessorDto"));
        assert!(output.contains("pub name: Option<String>"));
        assert!(output.contains("pub new_field: Option<bool>"));
    }

    #[test]
    fn test_merge_string_enum_union() {
        let td_old = TypeDef {
            name: "IncludedRegistries".to_string(),
            kind: TypeKind::StringEnum(vec!["NIFI".into(), "JVM".into()]),
            fields: vec![],
            doc: None,
        };
        let td_new = TypeDef {
            name: "IncludedRegistries".to_string(),
            kind: TypeKind::StringEnum(vec!["NIFI".into(), "JVM".into(), "VERSION_INFO".into()]),
            fields: vec![],
            doc: None,
        };
        let spec_a = make_spec(vec![td_old]);
        let spec_b = make_spec(vec![td_new]);
        let files = emit_types_from_specs(&[("2.7.2", &spec_a), ("2.8.0", &spec_b)]);
        let output = all_content(&files);
        assert!(output.contains("pub enum IncludedRegistries"));
        assert!(output.contains("Nifi"));
        assert!(output.contains("Jvm"));
        assert!(output.contains("VersionInfo"));
    }

    #[test]
    fn test_type_only_in_one_version() {
        let td = TypeDef {
            name: "NewInV2Dto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![make_field("id", FieldType::Opt(Box::new(FieldType::Str)))],
            doc: None,
        };
        let spec_a = make_spec(vec![]);
        let spec_b = make_spec(vec![td]);
        let files = emit_types_from_specs(&[("2.7.2", &spec_a), ("2.8.0", &spec_b)]);
        let output = all_content(&files);
        assert!(output.contains("pub struct NewInV2Dto"));
        assert!(output.contains("pub id: Option<String>"));
    }

    fn make_field_with_doc(name: &str, ty: FieldType, doc: &str) -> Field {
        Field {
            rust_name: name.to_string(),
            serde_name: name.to_string(),
            ty,
            doc: Some(doc.to_string()),
            read_only: false,
            deprecated: false,
        }
    }

    #[test]
    fn dynamic_types_emit_non_exhaustive_on_struct() {
        let td = TypeDef {
            name: "AboutDto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![
                make_field_with_doc(
                    "version",
                    FieldType::Opt(Box::new(FieldType::Str)),
                    "The NiFi version",
                ),
                make_field("title", FieldType::Str),
            ],
            doc: Some("Information about the NiFi instance".to_string()),
        };
        let spec = make_spec(vec![td]);
        let files = emit_types_from_specs(&[("2.8.0", &spec)]);
        let output = all_content(&files);
        // non_exhaustive attribute on struct
        assert!(
            output.contains("#[non_exhaustive]"),
            "missing #[non_exhaustive] on struct"
        );
        // struct-level doc comment
        assert!(
            output.contains("/// Information about the NiFi instance"),
            "missing struct doc comment"
        );
        // field-level doc comment
        assert!(
            output.contains("/// The NiFi version"),
            "missing field doc comment"
        );
        // skip_serializing_if on Option fields
        assert!(
            output.contains("#[serde(skip_serializing_if = \"Option::is_none\")]"),
            "missing skip_serializing_if"
        );
    }

    #[test]
    fn dynamic_types_emit_non_exhaustive_on_enum() {
        let td = TypeDef {
            name: "DiagnosticLevel".to_string(),
            kind: TypeKind::StringEnum(vec!["BASIC".into(), "VERBOSE".into()]),
            fields: vec![],
            doc: None,
        };
        let spec = make_spec(vec![td]);
        let files = emit_types_from_specs(&[("2.8.0", &spec)]);
        let output = all_content(&files);
        assert!(
            output.contains("pub enum DiagnosticLevel"),
            "missing enum declaration"
        );
        assert!(
            output.contains("#[non_exhaustive]"),
            "missing #[non_exhaustive] on enum"
        );
    }

    #[test]
    fn dynamic_types_split_per_tag() {
        // AboutDto and AboutEntity are referenced by the "flow" tag
        // PositionDto is not referenced by any tag, so it goes to common.rs
        let about_dto = TypeDef {
            name: "AboutDto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![make_field(
                "version",
                FieldType::Opt(Box::new(FieldType::Str)),
            )],
            doc: None,
        };
        let about_entity = TypeDef {
            name: "AboutEntity".to_string(),
            kind: TypeKind::Entity {
                field: "about".into(),
                inner: "AboutDto".into(),
            },
            fields: vec![],
            doc: None,
        };
        let position_dto = TypeDef {
            name: "PositionDto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![make_field("x", FieldType::F64)],
            doc: None,
        };

        let flow_tag = make_tag("flow", vec!["AboutEntity"]);
        let spec = make_spec_with_tags(vec![about_dto, about_entity, position_dto], vec![flow_tag]);

        let files = emit_types_from_specs(&[("2.8.0", &spec)]);
        let filenames: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();

        // Must contain mod.rs, flow.rs, and common.rs
        assert!(
            filenames.contains(&"mod.rs"),
            "missing mod.rs; got: {filenames:?}"
        );
        assert!(
            filenames.contains(&"flow.rs"),
            "missing flow.rs; got: {filenames:?}"
        );
        assert!(
            filenames.contains(&"common.rs"),
            "missing common.rs; got: {filenames:?}"
        );

        let flow_content = files
            .iter()
            .find(|(n, _)| n == "flow.rs")
            .unwrap()
            .1
            .as_str();
        let common_content = files
            .iter()
            .find(|(n, _)| n == "common.rs")
            .unwrap()
            .1
            .as_str();

        // AboutEntity is exclusively referenced by flow -> flow.rs
        assert!(
            flow_content.contains("AboutEntity"),
            "flow.rs should contain AboutEntity"
        );
        // PositionDto is not referenced by any tag -> common.rs
        assert!(
            common_content.contains("PositionDto"),
            "common.rs should contain PositionDto"
        );
        // AboutDto is not directly referenced (AboutEntity is, not AboutDto itself) -> common.rs
        assert!(
            common_content.contains("AboutDto"),
            "common.rs should contain AboutDto"
        );
    }

    fn spec_with_about() -> ApiSpec {
        ApiSpec {
            tags: vec![TagGroup {
                tag: "Flow".to_string(),
                struct_name: "Flow".to_string(),
                module_name: "flow".to_string(),
                accessor_fn: "flow".to_string(),
                types: vec![],
                endpoints: vec![Endpoint {
                    method: HttpMethod::Get,
                    path: "/flow/about".to_string(),
                    fn_name: "get_about_info".to_string(),
                    raw_operation_id: "getAboutInfo".to_string(),
                    doc: None,
                    description: None,
                    path_params: vec![],
                    request_type: None,
                    body_kind: None,
                    body_doc: None,
                    multipart_fields: Vec::new(),
                    response_type: Some("AboutEntity".to_string()),
                    response_inner: Some("AboutDto".to_string()),
                    response_field: Some("about".to_string()),
                    response_kind: crate::content_type::ResponseBodyKind::Json {
                        schema_ref: "AboutEntity".to_string(),
                    },
                    query_params: vec![],
                    header_params: vec![],
                    success_responses: vec![],
                    error_responses: vec![],
                    security: None,
                }],
            }],
            all_types: vec![
                TypeDef {
                    name: "AboutEntity".to_string(),
                    kind: TypeKind::Entity {
                        field: "about".to_string(),
                        inner: "AboutDto".to_string(),
                    },
                    fields: vec![],
                    doc: None,
                },
                TypeDef {
                    name: "AboutDto".to_string(),
                    kind: TypeKind::Dto,
                    fields: vec![Field {
                        rust_name: "version".to_string(),
                        serde_name: "version".to_string(),
                        ty: FieldType::Opt(Box::new(FieldType::Str)),
                        doc: None,
                        read_only: false,
                        deprecated: false,
                    }],
                    doc: None,
                },
            ],
        }
    }

    #[test]
    fn merge_collects_inline_enum_helper_from_field() {
        let td = TypeDef {
            name: "ScheduleComponentsEntity".to_string(),
            kind: TypeKind::Dto,
            fields: vec![Field {
                rust_name: "state".to_string(),
                serde_name: "state".to_string(),
                ty: FieldType::Opt(Box::new(FieldType::Enum(vec![
                    "RUNNING".into(),
                    "STOPPED".into(),
                ]))),
                doc: Some("The desired state".to_string()),
                read_only: false,
                deprecated: false,
            }],
            doc: None,
        };
        let spec = make_spec(vec![td]);
        let (_merged, inline_enums) =
            merge_all_types(&[("2.8.0", &spec)], &TypeOwners::new([&spec]));
        let helper = inline_enums
            .get("ScheduleComponentsEntityState")
            .expect("helper not collected");
        assert_eq!(helper.parent_dto, "ScheduleComponentsEntity");
        assert_eq!(helper.parent_field, "state");
        assert_eq!(
            helper.variants.iter().cloned().collect::<Vec<_>>(),
            vec!["RUNNING".to_string(), "STOPPED".to_string()],
        );
        assert_eq!(helper.field_doc.as_deref(), Some("The desired state"));
        assert_eq!(helper.owner_tag, None); // no tag refers to it, so it goes to common.rs
    }

    #[test]
    fn merge_unions_inline_enum_variants_across_versions() {
        let make = |variants: Vec<String>| TypeDef {
            name: "Dto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![Field {
                rust_name: "state".to_string(),
                serde_name: "state".to_string(),
                ty: FieldType::Opt(Box::new(FieldType::Enum(variants))),
                doc: None,
                read_only: false,
                deprecated: false,
            }],
            doc: None,
        };
        let spec_a = make_spec(vec![make(vec!["A".into(), "B".into()])]);
        let spec_b = make_spec(vec![make(vec!["B".into(), "C".into()])]);
        let (_merged, inline_enums) = merge_all_types(
            &[("2.7.2", &spec_a), ("2.8.0", &spec_b)],
            &TypeOwners::new([&spec_a, &spec_b]),
        );
        let helper = inline_enums.get("DtoState").expect("helper not collected");
        assert_eq!(
            helper.variants.iter().cloned().collect::<Vec<_>>(),
            vec!["A".to_string(), "B".to_string(), "C".to_string()],
        );
    }

    #[test]
    fn merge_resolves_owner_tag_from_single_referencing_tag() {
        let td_single = TypeDef {
            name: "Dto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![Field {
                rust_name: "state".to_string(),
                serde_name: "state".to_string(),
                ty: FieldType::Opt(Box::new(FieldType::Enum(vec!["A".into()]))),
                doc: None,
                read_only: false,
                deprecated: false,
            }],
            doc: None,
        };
        let td_shared = TypeDef {
            name: "Shared".to_string(),
            kind: TypeKind::Dto,
            fields: vec![Field {
                rust_name: "kind".to_string(),
                serde_name: "kind".to_string(),
                ty: FieldType::Opt(Box::new(FieldType::Enum(vec!["X".into()]))),
                doc: None,
                read_only: false,
                deprecated: false,
            }],
            doc: None,
        };
        let spec = make_spec_with_tags(
            vec![td_single, td_shared],
            vec![
                make_tag("flow", vec!["Dto", "Shared"]),
                make_tag("processors", vec!["Shared"]),
            ],
        );
        let (_merged, inline_enums) =
            merge_all_types(&[("2.8.0", &spec)], &TypeOwners::new([&spec]));

        let dto_state = inline_enums
            .get("DtoState")
            .expect("DtoState helper missing");
        assert_eq!(
            dto_state.owner_tag.as_deref(),
            Some("flow"),
            "single-tag-referenced parent should set owner_tag = Some(tag)"
        );

        let shared_kind = inline_enums
            .get("SharedKind")
            .expect("SharedKind helper missing");
        assert_eq!(
            shared_kind.owner_tag, None,
            "multi-tag-referenced parent should set owner_tag = None"
        );
    }

    #[test]
    #[should_panic(expected = "inline-enum helper name collision")]
    fn merge_panics_when_two_dtos_resolve_to_same_helper_name() {
        // `Foo.bar_state` and `FooBar.state` both become `FooBarState`.
        let dto = |name: &str, field: &str| TypeDef {
            name: name.to_string(),
            kind: TypeKind::Dto,
            fields: vec![make_field(field, FieldType::Enum(vec!["A".to_string()]))],
            doc: None,
        };
        let spec = make_spec(vec![dto("Foo", "bar_state"), dto("FooBar", "state")]);
        merge_all_types(&[("2.8.0", &spec)], &TypeOwners::new([&spec]));
    }

    #[test]
    fn emit_types_produces_per_tag_files() {
        let canonical = canonicalize(&[("2.8.0".to_string(), spec_with_about())]);
        let files = emit_types(&canonical);
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"mod.rs"));
        assert!(names.contains(&"common.rs") || names.iter().any(|n| n.starts_with("flow")));
        let all_content: String = files.iter().map(|(_, c)| c.as_str()).collect();
        assert!(all_content.contains("AboutDto"));
        assert!(all_content.contains("version"));
    }

    #[test]
    fn emit_inline_enum_helper_renders_full_block() {
        let helper = InlineEnumHelper {
            parent_dto: "ScheduleComponentsEntity".into(),
            parent_field: "state".into(),
            field_doc: Some("The desired state of the descendant components".into()),
            owner_tag: Some("flow".into()),
            variants: BTreeSet::from([
                "DISABLED".to_string(),
                "ENABLED".to_string(),
                "RUNNING".to_string(),
                "STOPPED".to_string(),
            ]),
        };
        let mut out = String::new();
        super::emit_inline_enum_helper(&mut out, "ScheduleComponentsEntityState", &helper);
        // doc preamble
        assert!(out.contains("/// Wire values for `ScheduleComponentsEntity::state`."));
        assert!(out.contains("/// The field itself is `Option<String>`"));
        // field-doc passthrough
        assert!(out.contains("/// The desired state of the descendant components"));
        // enum + non_exhaustive
        assert!(out.contains("#[non_exhaustive]"));
        assert!(out.contains("pub enum ScheduleComponentsEntityState {"));
        // variants in BTreeSet (alphabetic) order
        let disabled = out.find("Disabled,").unwrap();
        let enabled = out.find("Enabled,").unwrap();
        let running = out.find("Running,").unwrap();
        let stopped = out.find("Stopped,").unwrap();
        assert!(disabled < enabled && enabled < running && running < stopped);
        // as_str
        assert!(out.contains("pub fn as_str(&self) -> &'static str"));
        assert!(out.contains("Self::Running => \"RUNNING\""));
        // from_wire
        assert!(out.contains("pub fn from_wire(s: &str) -> Option<Self>"));
        assert!(out.contains("\"RUNNING\" => Some(Self::Running)"));
        assert!(out.contains("_ => None,"));
        // Display
        assert!(out.contains("impl std::fmt::Display for ScheduleComponentsEntityState"));
        // From<T> for String
        assert!(out.contains("impl From<ScheduleComponentsEntityState> for String"));
        // No serde derives, the enum is not part of a DTO
        assert!(
            !out.contains("Deserialize") && !out.contains("Serialize"),
            "helper must not have serde derives"
        );
    }

    #[test]
    fn helpers_land_in_owner_tag_file() {
        let dto = TypeDef {
            name: "ScheduleComponentsEntity".to_string(),
            kind: TypeKind::Dto,
            fields: vec![Field {
                rust_name: "state".to_string(),
                serde_name: "state".to_string(),
                ty: FieldType::Opt(Box::new(FieldType::Enum(vec![
                    "RUNNING".into(),
                    "STOPPED".into(),
                ]))),
                doc: None,
                read_only: false,
                deprecated: false,
            }],
            doc: None,
        };
        let flow_tag = make_tag("flow", vec!["ScheduleComponentsEntity"]);
        let spec = make_spec_with_tags(vec![dto], vec![flow_tag]);
        let files = emit_types_from_specs(&[("2.8.0", &spec)]);
        let flow = files
            .iter()
            .find(|(n, _)| n == "flow.rs")
            .expect("flow.rs missing")
            .1
            .as_str();
        assert!(
            flow.contains("pub enum ScheduleComponentsEntityState"),
            "helper enum should land in flow.rs"
        );
        let common = files
            .iter()
            .find(|(n, _)| n == "common.rs")
            .expect("common.rs missing")
            .1
            .as_str();
        assert!(
            !common.contains("pub enum ScheduleComponentsEntityState"),
            "helper enum should NOT land in common.rs"
        );
    }

    #[test]
    fn helper_for_unreferenced_dto_lands_in_common_rs() {
        let dto = TypeDef {
            name: "OrphanDto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![Field {
                rust_name: "kind".to_string(),
                serde_name: "kind".to_string(),
                ty: FieldType::Opt(Box::new(FieldType::Enum(vec!["A".into(), "B".into()]))),
                doc: None,
                read_only: false,
                deprecated: false,
            }],
            doc: None,
        };
        let spec = make_spec(vec![dto]); // no tags reference OrphanDto
        let files = emit_types_from_specs(&[("2.8.0", &spec)]);
        let common = files
            .iter()
            .find(|(n, _)| n == "common.rs")
            .expect("common.rs missing")
            .1
            .as_str();
        assert!(common.contains("pub enum OrphanDtoKind"));
    }

    #[test]
    fn dto_field_stays_option_string_alongside_helper() {
        let dto = TypeDef {
            name: "ScheduleComponentsEntity".to_string(),
            kind: TypeKind::Dto,
            fields: vec![Field {
                rust_name: "state".to_string(),
                serde_name: "state".to_string(),
                ty: FieldType::Opt(Box::new(FieldType::Enum(vec!["RUNNING".into()]))),
                doc: None,
                read_only: false,
                deprecated: false,
            }],
            doc: None,
        };
        let spec = make_spec(vec![dto]);
        let files = emit_types_from_specs(&[("2.8.0", &spec)]);
        let output = all_content(&files);
        // The struct field MUST remain Option<String>, not Option<HelperEnum>.
        assert!(
            output.contains("pub state: Option<String>"),
            "DTO field should be Option<String>; got:\n{output}"
        );
        // Helper still emitted.
        assert!(output.contains("pub enum ScheduleComponentsEntityState"));
    }

    #[test]
    fn dynamic_type_files_have_module_level_doc() {
        let dto = TypeDef {
            name: "AboutDto".to_string(),
            kind: TypeKind::Dto,
            fields: vec![make_field(
                "version",
                FieldType::Opt(Box::new(FieldType::Str)),
            )],
            doc: None,
        };
        let flow_tag = make_tag("flow", vec!["AboutDto"]);
        let spec = make_spec_with_tags(vec![dto], vec![flow_tag]);
        let files = emit_types_from_specs(&[("2.8.0", &spec)]);
        for (name, content) in &files {
            if name == "mod.rs" {
                continue;
            }
            assert!(
                content.starts_with("//!"),
                "{name} should start with //! doc block; got:\n{}",
                &content[..content.len().min(120)]
            );
            assert!(
                content.contains("Generated dynamic types"),
                "{name} module doc missing"
            );
        }
    }
}
