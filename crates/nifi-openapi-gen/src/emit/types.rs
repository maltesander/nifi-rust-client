use crate::emit::common::{InlineEnumMode, emit_doc_comment, field_type_to_rust};
use crate::emit::types_shared::{self, TypeOwners};
use crate::parser::{ApiSpec, TypeDef, TypeKind};
use crate::util::wire_to_pascal;

/// Returns a list of `(filename, content)` pairs for the `types` module of one
/// NiFi version:
///
/// - `"mod.rs"`: module declarations and glob re-exports
/// - `"common.rs"`: types that no tag or several tags refer to
/// - `"<tag>.rs"`: types that only this tag refers to
pub fn emit_types(spec: &ApiSpec) -> Vec<(String, String)> {
    TypeOwners::new([spec]).emit_files(
        &spec.all_types,
        |t| t.name.as_str(),
        |types, _| emit_type_file(types),
    )
}

fn emit_type_file(types: &[&TypeDef]) -> String {
    let mut out = String::new();
    out.push_str("#[allow(unused_imports)]\n");
    out.push_str("use serde::{Deserialize, Serialize};\n");
    // Import sibling modules' types so cross-file $ref fields compile.
    out.push_str("#[allow(unused_imports)]\n");
    out.push_str("use super::*;\n\n");
    for typedef in types {
        emit_type(&mut out, typedef);
    }
    crate::util::format_source(&out)
}

fn emit_type(out: &mut String, t: &TypeDef) {
    match &t.kind {
        TypeKind::Dto => emit_dto(out, t),
        TypeKind::Entity { field, inner } => {
            types_shared::emit_entity(out, &t.name, field, inner, t.doc.as_deref());
        }
        TypeKind::StringEnum(variants) => emit_query_param_enum(out, &t.name, variants),
    }
}

fn emit_dto(out: &mut String, t: &TypeDef) {
    for field in &t.fields {
        if let Some(variants) = crate::emit::common::extract_inline_enum_variants(&field.ty) {
            let enum_name = format!("{}{}", t.name, wire_to_pascal(&field.rust_name));
            emit_field_enum(out, &enum_name, &variants);
        }
    }
    if let Some(doc) = &t.doc {
        emit_doc_comment(out, doc, "");
    }
    out.push_str("#[derive(Debug, Clone, Default, Deserialize, Serialize)]\n");
    out.push_str("#[serde(rename_all = \"camelCase\")]\n");
    out.push_str(&format!("pub struct {} {{\n", t.name));
    for field in &t.fields {
        let mode = InlineEnumMode::Extract {
            struct_name: &t.name,
            field_name: &field.rust_name,
        };
        let rust_ty = field_type_to_rust(&field.ty, &t.name, mode);
        types_shared::emit_field(out, field, &rust_ty, false);
    }
    out.push_str("}\n\n");
}

/// Enum type of a DTO field.
fn emit_field_enum(out: &mut String, name: &str, variants: &[String]) {
    out.push_str("#[derive(Debug, Clone, Default, Deserialize, Serialize)]\n");
    out.push_str(&format!("pub enum {name} {{\n    #[default]\n"));
    types_shared::emit_serde_variants(out, variants);
    out.push_str(&format!("}}\n\nimpl {name} {{\n"));
    types_shared::emit_as_str(out, variants);
    out.push_str("}\n\n");
}

/// Enum type of a query param. It has no `Default`, because the params are
/// optional and `None` is the default.
fn emit_query_param_enum(out: &mut String, name: &str, variants: &[String]) {
    out.push_str("#[derive(Debug, Clone, Deserialize, Serialize)]\n");
    out.push_str(&format!("pub enum {name} {{\n"));
    types_shared::emit_serde_variants(out, variants);
    out.push_str("}\n\n");
    types_shared::emit_display(out, name, variants);
}

#[cfg(test)]
mod tests {
    #[test]
    fn static_string_enum_emits_as_str() {
        let mut out = String::new();
        super::emit_field_enum(
            &mut out,
            "ScheduleComponentsEntityState",
            &["RUNNING".into(), "STOPPED".into(), "DISABLED".into()],
        );
        assert!(
            out.contains("pub fn as_str(&self) -> &'static str"),
            "missing as_str method: {out}"
        );
        assert!(out.contains("Self::Running => \"RUNNING\""));
        assert!(out.contains("Self::Stopped => \"STOPPED\""));
        assert!(out.contains("Self::Disabled => \"DISABLED\""));
    }
}
