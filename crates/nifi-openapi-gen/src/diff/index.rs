//! Type-reachability: associate types with the tags that refer to them.

use std::collections::{HashMap, HashSet};

use crate::emit::types_shared::types_referenced_by_tag;
use crate::parser::{ApiSpec, FieldType, TypeDef, TypeKind};

/// Map each type name to the sorted list of tags that use it, directly in an
/// endpoint signature or through the fields of another type.
pub(super) fn type_tag_index(spec: &ApiSpec) -> HashMap<String, Vec<String>> {
    let type_map: HashMap<&str, &TypeDef> = spec
        .all_types
        .iter()
        .map(|t| (t.name.as_str(), t))
        .collect();
    let mut index: HashMap<String, Vec<String>> = HashMap::new();

    for tag in &spec.tags {
        let mut frontier: Vec<String> = types_referenced_by_tag(tag).into_iter().collect();
        let mut visited: HashSet<String> = HashSet::new();
        while let Some(name) = frontier.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            let Some(type_def) = type_map.get(name.as_str()) else {
                continue;
            };
            if let TypeKind::Entity { inner, .. } = &type_def.kind {
                frontier.push(inner.clone());
            }
            let field_refs = type_def
                .fields
                .iter()
                .filter_map(|f| field_type_ref_name(&f.ty));
            frontier.extend(field_refs.map(String::from));
        }
        for name in visited {
            index.entry(name).or_default().push(tag.tag.clone());
        }
    }

    for tags in index.values_mut() {
        tags.sort();
        tags.dedup();
    }
    index
}

/// The named type inside a field type, if there is one.
fn field_type_ref_name(ty: &FieldType) -> Option<&str> {
    match ty {
        FieldType::Ref(name) => Some(name.as_str()),
        FieldType::List(inner) | FieldType::Opt(inner) | FieldType::Map(inner) => {
            field_type_ref_name(inner)
        }
        FieldType::Str
        | FieldType::DateTimeStr
        | FieldType::Bool
        | FieldType::I32
        | FieldType::I64
        | FieldType::F64
        | FieldType::Enum(_) => None,
    }
}
