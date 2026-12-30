//! Tests for how `emit::dynamic::emit_types` merges type definitions from
//! several NiFi versions.

use nifi_openapi_gen::canonical::canonicalize;
use nifi_openapi_gen::emit::dynamic::emit_types;
use nifi_openapi_gen::parser::{ApiSpec, Field, FieldType, TypeDef, TypeKind};

fn about_dto(doc: &str) -> TypeDef {
    TypeDef {
        name: "AboutDto".to_string(),
        kind: TypeKind::Dto,
        fields: vec![Field {
            rust_name: "title".to_string(),
            serde_name: "title".to_string(),
            ty: FieldType::Opt(Box::new(FieldType::Str)),
            doc: Some(format!("{doc} field")),
            read_only: false,
            deprecated: false,
        }],
        doc: Some(format!("{doc} type")),
    }
}

fn emit(specs: &[(&str, Vec<TypeDef>)]) -> String {
    let parsed: Vec<(String, ApiSpec)> = specs
        .iter()
        .map(|(version, all_types)| {
            let spec = ApiSpec {
                tags: vec![],
                all_types: all_types.clone(),
            };
            (version.to_string(), spec)
        })
        .collect();
    emit_types(&canonicalize(&parsed))
        .into_iter()
        .map(|(_, content)| content)
        .collect()
}

/// "2.10.0" sorts first as a string and "2.9.0" is the oldest, so neither
/// lexical nor oldest-first order passes.
#[test]
fn docs_come_from_the_newest_version() {
    let out = emit(&[
        ("2.9.0", vec![about_dto("2.9")]),
        ("2.10.0", vec![about_dto("2.10")]),
        ("2.11.0", vec![about_dto("2.11")]),
    ]);
    assert!(out.contains("/// 2.11 type"), "got:\n{out}");
    assert!(out.contains("/// 2.11 field"), "got:\n{out}");
    assert!(!out.contains("2.10 "), "got:\n{out}");
}

#[test]
fn entity_keeps_its_doc_and_omits_an_unset_field() {
    let entity = TypeDef {
        name: "AboutEntity".to_string(),
        kind: TypeKind::Entity {
            field: "about".to_string(),
            inner: "AboutDto".to_string(),
        },
        fields: vec![],
        doc: Some("Wraps the about info.".to_string()),
    };
    let out = emit(&[("2.8.0", vec![about_dto("2.8"), entity])]);
    assert!(out.contains("/// Wraps the about info."), "got:\n{out}");
    assert!(
        out.contains(
            "#[serde(skip_serializing_if = \"Option::is_none\")]\n    pub about: Option<AboutDto>"
        ),
        "got:\n{out}"
    );
}

#[test]
fn read_only_fields_say_so() {
    let mut dto = about_dto("About");
    dto.fields[0].read_only = true;
    let out = emit(&[("2.9.0", vec![dto])]);
    assert!(out.contains("Read-only, set by NiFi."), "{out}");
}
