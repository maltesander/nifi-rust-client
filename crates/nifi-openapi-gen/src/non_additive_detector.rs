//! Non-additive-change detector.
//!
//! Runs during canonicalization to enforce the monotonic-additive
//! assumption on supported NiFi specs. When a new spec removes or
//! semantically changes something that a previous spec declared, the
//! detector emits a `NonAdditiveChange` variant. The caller panics
//! unless [`NonAdditiveOverrides::approved`] accepts the change.
//!
//! [`NonAdditiveOverrides::approved`]: crate::non_additive_overrides::NonAdditiveOverrides::approved

use std::collections::{BTreeMap, BTreeSet};

use crate::canonical::CanonicalSpec;
use crate::emit::common::response_return_type;
use crate::non_additive_overrides::NonAdditiveOverride;
use crate::parser::{
    ApiSpec, Endpoint, Field, FieldType, HttpMethod, QueryParamType, TypeDef, TypeKind,
};

/// Returns `true` if the `spec` field type is a compatible evolution
/// of the `canonical` field type. Compatible means:
/// - Identical, or
/// - Both inline `Enum(a)` and `Enum(b)` where every variant in `a` is still
///   present in `b` (variant additions are additive, removals/renames are not), or
/// - Both `Opt<T>`, `List<T>`, or `Map<T>` and their inner types are compatible.
fn field_types_compatible(canonical: &FieldType, spec: &FieldType) -> bool {
    use FieldType::*;
    match (canonical, spec) {
        (Enum(a), Enum(b)) => a.iter().all(|v| b.contains(v)),
        (Opt(a), Opt(b)) => field_types_compatible(a, b),
        (List(a), List(b)) => field_types_compatible(a, b),
        (Map(a), Map(b)) => field_types_compatible(a, b),
        _ => canonical == spec,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NonAdditiveChange {
    EndpointRemoved {
        method: HttpMethod,
        path: String,
        previous_versions: Vec<String>,
        missing_in: String,
    },
    TypeRemoved {
        type_name: String,
        previous_versions: Vec<String>,
        missing_in: String,
    },
    FieldRemoved {
        type_name: String,
        field: String,
        previous_versions: Vec<String>,
        missing_in: String,
    },
    FieldTypeChanged {
        type_name: String,
        field: String,
        from: FieldType,
        to: FieldType,
        previous_versions: Vec<String>,
        changed_in: String,
    },
    EnumVariantRemoved {
        enum_name: String,
        variant: String,
        previous_versions: Vec<String>,
        missing_in: String,
    },
    /// A type switched between DTO, envelope and string enum, or an envelope
    /// now wraps something else.
    TypeKindChanged {
        type_name: String,
        from: String,
        to: String,
        previous_versions: Vec<String>,
        changed_in: String,
    },
    /// Methods are grouped by tag, so this moves the generated method.
    EndpointTagChanged {
        method: HttpMethod,
        path: String,
        from: String,
        to: String,
        previous_versions: Vec<String>,
        changed_in: String,
    },
    QueryParamRemoved {
        method: HttpMethod,
        path: String,
        param: String,
        previous_versions: Vec<String>,
        missing_in: String,
    },
    /// A query parameter, header or form field changed, or a new one appeared that
    /// servers of older versions cannot be asked to accept.
    ParamChanged {
        method: HttpMethod,
        path: String,
        param: String,
        from: String,
        to: String,
        previous_versions: Vec<String>,
        changed_in: String,
    },
    RequestTypeChanged {
        method: HttpMethod,
        path: String,
        from: String,
        to: String,
        previous_versions: Vec<String>,
        changed_in: String,
    },
    ResponseTypeChanged {
        method: HttpMethod,
        path: String,
        from: String,
        to: String,
        previous_versions: Vec<String>,
        changed_in: String,
    },
}

/// Run all rules over the (canonical, new-spec) pair.
///
/// `canonical` is the in-progress canonical spec built from all
/// previously-merged versions. `version` is the spec being evaluated.
/// Returns every rule hit as a `NonAdditiveChange`. Caller is responsible
/// for consulting the override table and panicking on residual changes.
pub fn check(canonical: &CanonicalSpec, version: &str, spec: &ApiSpec) -> Vec<NonAdditiveChange> {
    let mut out = Vec::new();
    check_endpoints(canonical, version, spec, &mut out);
    check_type_removed(canonical, version, spec, &mut out);
    check_type_kind_changed(canonical, version, spec, &mut out);
    check_field_removed_or_retyped(canonical, version, spec, &mut out);
    check_enum_variant_removed(canonical, version, spec, &mut out);
    out
}

fn check_type_removed(
    canonical: &CanonicalSpec,
    version: &str,
    spec: &ApiSpec,
    out: &mut Vec<NonAdditiveChange>,
) {
    let spec_type_names: BTreeSet<&str> = spec.all_types.iter().map(|t| t.name.as_str()).collect();
    for (name, canonical_type) in &canonical.types {
        if !spec_type_names.contains(name.as_str()) {
            out.push(NonAdditiveChange::TypeRemoved {
                type_name: name.clone(),
                previous_versions: canonical_type.versions.to_vec(),
                missing_in: version.to_string(),
            });
        }
    }
}

fn check_field_removed_or_retyped(
    canonical: &CanonicalSpec,
    version: &str,
    spec: &ApiSpec,
    out: &mut Vec<NonAdditiveChange>,
) {
    let spec_types: std::collections::BTreeMap<&str, &TypeDef> = spec
        .all_types
        .iter()
        .map(|t| (t.name.as_str(), t))
        .collect();

    for (type_name, canonical_type) in &canonical.types {
        let Some(spec_type) = spec_types.get(type_name.as_str()) else {
            continue;
        };
        let spec_fields: std::collections::BTreeMap<&str, &Field> = spec_type
            .fields
            .iter()
            .map(|f| (f.rust_name.as_str(), f))
            .collect();

        for (field_name, canonical_field) in &canonical_type.fields {
            match spec_fields.get(field_name.as_str()) {
                None => out.push(NonAdditiveChange::FieldRemoved {
                    type_name: type_name.clone(),
                    field: field_name.clone(),
                    previous_versions: canonical_field.versions.to_vec(),
                    missing_in: version.to_string(),
                }),
                Some(spec_field)
                    if !field_types_compatible(&canonical_field.ty, &spec_field.ty) =>
                {
                    out.push(NonAdditiveChange::FieldTypeChanged {
                        type_name: type_name.clone(),
                        field: field_name.clone(),
                        from: canonical_field.ty.clone(),
                        to: spec_field.ty.clone(),
                        previous_versions: canonical_field.versions.to_vec(),
                        changed_in: version.to_string(),
                    });
                }
                _ => {}
            }
        }
    }
}

fn check_enum_variant_removed(
    canonical: &CanonicalSpec,
    version: &str,
    spec: &ApiSpec,
    out: &mut Vec<NonAdditiveChange>,
) {
    let spec_types: std::collections::BTreeMap<&str, &TypeDef> = spec
        .all_types
        .iter()
        .map(|t| (t.name.as_str(), t))
        .collect();

    for (type_name, canonical_type) in &canonical.types {
        let Some(spec_type) = spec_types.get(type_name.as_str()) else {
            continue;
        };
        let TypeKind::StringEnum(spec_variants) = &spec_type.kind else {
            continue;
        };
        let spec_variant_set: BTreeSet<&str> = spec_variants.iter().map(String::as_str).collect();

        for (variant_name, canonical_variant) in &canonical_type.variants {
            if !spec_variant_set.contains(variant_name.as_str()) {
                out.push(NonAdditiveChange::EnumVariantRemoved {
                    enum_name: type_name.clone(),
                    variant: variant_name.clone(),
                    previous_versions: canonical_variant.versions.to_vec(),
                    missing_in: version.to_string(),
                });
            }
        }
    }
}

/// Readable form of a type kind. Two kinds are compatible if these are equal,
/// so string enums leave out their variants, which have a rule of their own.
fn describe_kind(kind: &TypeKind) -> String {
    match kind {
        TypeKind::Dto => "DTO".to_string(),
        TypeKind::Entity { field, inner } => format!("envelope {{ {field}: {inner} }}"),
        TypeKind::StringEnum(_) => "string enum".to_string(),
    }
}

fn check_type_kind_changed(
    canonical: &CanonicalSpec,
    version: &str,
    spec: &ApiSpec,
    out: &mut Vec<NonAdditiveChange>,
) {
    for spec_type in &spec.all_types {
        let Some(canonical_type) = canonical.types.get(&spec_type.name) else {
            continue;
        };
        let from = describe_kind(&canonical_type.kind);
        let to = describe_kind(&spec_type.kind);
        if from != to {
            out.push(NonAdditiveChange::TypeKindChanged {
                type_name: spec_type.name.clone(),
                from,
                to,
                previous_versions: canonical_type.versions.to_vec(),
                changed_in: version.to_string(),
            });
        }
    }
}

/// Readable form of the request body that a generated method takes.
fn describe_request(ep: &Endpoint) -> String {
    match (&ep.body_kind, &ep.request_type) {
        (None, _) => "no body".to_string(),
        (Some(kind), None) => format!("{kind:?}"),
        (Some(kind), Some(ty)) => format!("{kind:?} {ty}"),
    }
}

/// What the signature of a method says about a parameter.
#[derive(Clone, PartialEq)]
struct ParamShape {
    required: bool,
    ty: String,
    enum_values: Vec<String>,
}

impl ParamShape {
    /// Whether callers written for `self` still work with `new`.
    fn accepts(&self, new: &Self) -> bool {
        self.required == new.required
            && self.ty == new.ty
            && self.enum_values.iter().all(|v| new.enum_values.contains(v))
    }
}

impl std::fmt::Display for ParamShape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let required = if self.required {
            "required"
        } else {
            "optional"
        };
        write!(f, "{required} {}", self.ty)?;
        if !self.enum_values.is_empty() {
            write!(f, " ({})", self.enum_values.join(", "))?;
        }
        Ok(())
    }
}

/// All parameters except those in the path, by location and name.
fn param_shapes(ep: &Endpoint) -> BTreeMap<String, ParamShape> {
    let query = ep.query_params.iter().map(|p| {
        let (ty, enum_values) = match &p.ty {
            QueryParamType::Enum(values) => ("enum".to_string(), values.clone()),
            QueryParamType::Str
            | QueryParamType::Bool
            | QueryParamType::I32
            | QueryParamType::I64
            | QueryParamType::F64 => (format!("{:?}", p.ty), Vec::new()),
        };
        (format!("query {}", p.name), p.required, ty, enum_values)
    });
    let headers = ep.header_params.iter().map(|p| {
        let name = format!("header {}", p.name);
        (name, p.required, "Str".to_string(), Vec::new())
    });
    let form = ep.multipart_fields.iter().map(|p| {
        let name = format!("form field {}", p.name);
        (name, p.required, format!("{:?}", p.ty), Vec::new())
    });
    query
        .chain(headers)
        .chain(form)
        .map(|(name, required, ty, enum_values)| {
            let shape = ParamShape {
                required,
                ty,
                enum_values,
            };
            (name, shape)
        })
        .collect()
}

/// Parameters that differ from their last declaration, as name, old and new shape.
///
/// New optional query parameters are fine, because the client checks the server
/// version for them. Removed ones have a rule of their own.
fn changed_params(previous: &[(&str, &Endpoint)], new: &Endpoint) -> Vec<(String, String, String)> {
    let mut old: BTreeMap<String, ParamShape> = BTreeMap::new();
    for (_, ep) in previous {
        old.extend(param_shapes(ep));
    }
    let new = param_shapes(new);
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    names
        .into_iter()
        .filter(|name| match (old.get(*name), new.get(*name)) {
            (Some(old), Some(new)) => !old.accepts(new),
            (Some(_), None) => !name.starts_with("query "),
            (None, Some(new)) => new.required || !name.starts_with("query "),
            (None, None) => false,
        })
        .map(|name| {
            let describe = |shape: Option<&ParamShape>| {
                shape.map_or("absent".to_string(), ParamShape::to_string)
            };
            (
                name.clone(),
                describe(old.get(name)),
                describe(new.get(name)),
            )
        })
        .collect()
}

/// Compare every known endpoint with the same endpoint in `spec`.
fn check_endpoints(
    canonical: &CanonicalSpec,
    version: &str,
    spec: &ApiSpec,
    out: &mut Vec<NonAdditiveChange>,
) {
    for (key, canonical_ep) in &canonical.endpoints {
        let method = &key.method;
        let path = &key.path;
        let previous_versions = canonical_ep.versions.to_vec();

        let Some((new, new_tag)) = spec.find_endpoint(method, path) else {
            out.push(NonAdditiveChange::EndpointRemoved {
                method: method.clone(),
                path: path.clone(),
                previous_versions,
                missing_in: version.to_string(),
            });
            continue;
        };

        if canonical_ep.tag != new_tag.tag {
            out.push(NonAdditiveChange::EndpointTagChanged {
                method: method.clone(),
                path: path.clone(),
                from: canonical_ep.tag.clone(),
                to: new_tag.tag.clone(),
                previous_versions: previous_versions.clone(),
                changed_in: version.to_string(),
            });
        }

        let previous: Vec<(&str, &Endpoint)> = canonical
            .specs_oldest_first()
            .into_iter()
            .filter_map(|(v, s)| s.find_endpoint(method, path).map(|(ep, _)| (v, ep)))
            .collect();

        let known_params: BTreeSet<&str> = previous
            .iter()
            .flat_map(|(_, ep)| ep.query_params.iter().map(|qp| qp.name.as_str()))
            .collect();
        for param in known_params {
            if new.query_params.iter().any(|qp| qp.name == param) {
                continue;
            }
            out.push(NonAdditiveChange::QueryParamRemoved {
                method: method.clone(),
                path: path.clone(),
                param: param.to_string(),
                previous_versions: previous
                    .iter()
                    .filter(|(_, ep)| ep.query_params.iter().any(|qp| qp.name == param))
                    .map(|(v, _)| v.to_string())
                    .collect(),
                missing_in: version.to_string(),
            });
        }

        for (param, from, to) in changed_params(&previous, new) {
            out.push(NonAdditiveChange::ParamChanged {
                method: method.clone(),
                path: path.clone(),
                param,
                from,
                to,
                previous_versions: previous_versions.clone(),
                changed_in: version.to_string(),
            });
        }

        let Some((_, latest)) = previous.last() else {
            continue;
        };
        let (from, to) = (describe_request(latest), describe_request(new));
        if from != to {
            out.push(NonAdditiveChange::RequestTypeChanged {
                method: method.clone(),
                path: path.clone(),
                from,
                to,
                previous_versions: previous_versions.clone(),
                changed_in: version.to_string(),
            });
        }
        let (from, to) = (
            response_return_type(latest, "types", false),
            response_return_type(new, "types", false),
        );
        if from != to {
            out.push(NonAdditiveChange::ResponseTypeChanged {
                method: method.clone(),
                path: path.clone(),
                from,
                to,
                previous_versions,
                changed_in: version.to_string(),
            });
        }
    }
}

impl NonAdditiveChange {
    pub fn rule_name(&self) -> &'static str {
        match self {
            Self::EndpointRemoved { .. } => "EndpointRemoved",
            Self::TypeRemoved { .. } => "TypeRemoved",
            Self::FieldRemoved { .. } => "FieldRemoved",
            Self::FieldTypeChanged { .. } => "FieldTypeChanged",
            Self::EnumVariantRemoved { .. } => "EnumVariantRemoved",
            Self::TypeKindChanged { .. } => "TypeKindChanged",
            Self::EndpointTagChanged { .. } => "EndpointTagChanged",
            Self::QueryParamRemoved { .. } => "QueryParamRemoved",
            Self::ParamChanged { .. } => "ParamChanged",
            Self::RequestTypeChanged { .. } => "RequestTypeChanged",
            Self::ResponseTypeChanged { .. } => "ResponseTypeChanged",
        }
    }

    /// The override entry that accepts exactly this change.
    pub(crate) fn to_override(&self, reason: &str) -> NonAdditiveOverride {
        let reason = reason.to_string();
        match self.clone() {
            Self::EndpointRemoved { method, path, .. } => NonAdditiveOverride::EndpointRemoved {
                method,
                path,
                reason,
                replaced_by: None,
            },
            Self::TypeRemoved { type_name, .. } => {
                NonAdditiveOverride::TypeRemoved { type_name, reason }
            }
            Self::FieldRemoved {
                type_name, field, ..
            } => NonAdditiveOverride::FieldRemoved {
                type_name,
                field,
                reason,
                replaced_by: None,
            },
            Self::FieldTypeChanged {
                type_name, field, ..
            } => NonAdditiveOverride::FieldTypeChanged {
                type_name,
                field,
                reason,
            },
            Self::EnumVariantRemoved {
                enum_name, variant, ..
            } => NonAdditiveOverride::EnumVariantRemoved {
                enum_name,
                variant,
                reason,
            },
            Self::TypeKindChanged { type_name, .. } => {
                NonAdditiveOverride::TypeKindChanged { type_name, reason }
            }
            Self::EndpointTagChanged { method, path, .. } => {
                NonAdditiveOverride::EndpointTagChanged {
                    method,
                    path,
                    reason,
                }
            }
            Self::QueryParamRemoved {
                method,
                path,
                param,
                ..
            } => NonAdditiveOverride::QueryParamRemoved {
                method,
                path,
                param,
                reason,
                replaced_by: None,
            },
            Self::ParamChanged {
                method,
                path,
                param,
                ..
            } => NonAdditiveOverride::ParamChanged {
                method,
                path,
                param,
                reason,
            },
            Self::RequestTypeChanged { method, path, .. } => {
                NonAdditiveOverride::RequestTypeChanged {
                    method,
                    path,
                    reason,
                }
            }
            Self::ResponseTypeChanged { method, path, .. } => {
                NonAdditiveOverride::ResponseTypeChanged {
                    method,
                    path,
                    reason,
                }
            }
        }
    }

    fn location(&self) -> String {
        match self {
            Self::EndpointRemoved { method, path, .. }
            | Self::EndpointTagChanged { method, path, .. }
            | Self::RequestTypeChanged { method, path, .. }
            | Self::ResponseTypeChanged { method, path, .. } => {
                format!("{} {path}", method.as_str())
            }
            Self::QueryParamRemoved {
                method,
                path,
                param,
                ..
            } => format!("{} {path}?{param}", method.as_str()),
            Self::ParamChanged {
                method,
                path,
                param,
                ..
            } => format!("{} {path}, {param}", method.as_str()),
            Self::TypeRemoved { type_name, .. } | Self::TypeKindChanged { type_name, .. } => {
                type_name.clone()
            }
            Self::FieldRemoved {
                type_name, field, ..
            }
            | Self::FieldTypeChanged {
                type_name, field, ..
            } => format!("{type_name}.{field}"),
            Self::EnumVariantRemoved {
                enum_name, variant, ..
            } => format!("{enum_name}::{variant}"),
        }
    }

    pub fn panic_message(&self, spec_path: &str) -> String {
        let rule = self.rule_name();
        let location = self.location();
        let (from, to) = match self {
            Self::EndpointRemoved {
                previous_versions,
                missing_in,
                ..
            }
            | Self::TypeRemoved {
                previous_versions,
                missing_in,
                ..
            }
            | Self::FieldRemoved {
                previous_versions,
                missing_in,
                ..
            }
            | Self::EnumVariantRemoved {
                previous_versions,
                missing_in,
                ..
            }
            | Self::QueryParamRemoved {
                previous_versions,
                missing_in,
                ..
            } => (
                format!("present in {}", previous_versions.join(", ")),
                format!("absent in {missing_in} ({spec_path})"),
            ),
            Self::FieldTypeChanged {
                from,
                to,
                previous_versions,
                changed_in,
                ..
            } => (
                format!("{from:?} in {}", previous_versions.join(", ")),
                format!("{to:?} in {changed_in} ({spec_path})"),
            ),
            Self::TypeKindChanged {
                from,
                to,
                previous_versions,
                changed_in,
                ..
            }
            | Self::EndpointTagChanged {
                from,
                to,
                previous_versions,
                changed_in,
                ..
            }
            | Self::ParamChanged {
                from,
                to,
                previous_versions,
                changed_in,
                ..
            }
            | Self::RequestTypeChanged {
                from,
                to,
                previous_versions,
                changed_in,
                ..
            }
            | Self::ResponseTypeChanged {
                from,
                to,
                previous_versions,
                changed_in,
                ..
            } => (
                format!("{from} in {}", previous_versions.join(", ")),
                format!("{to} in {changed_in} ({spec_path})"),
            ),
        };
        let entry = self
            .to_override("<why this is safe>")
            .as_source()
            .replace('\n', "\n           ");

        format!(
            "nifi-openapi-gen: non-additive change detected\n  \
             rule:     {rule}\n  \
             location: {location}\n  \
             from:     {from}\n  \
             to:       {to}\n\n  \
             The client merges all supported versions, and older servers have to keep\n  \
             working. This change needs a human decision.\n\n  \
             How to proceed:\n    \
             1. If the merged API should keep the old shape, add this entry to\n       \
                NonAdditiveOverrides::approved in\n       \
                crates/nifi-openapi-gen/src/non_additive_overrides.rs:\n           \
                    {entry}\n    \
             2. If the endpoint or type needs different code per version, open an issue\n       \
                first. The merged API cannot represent that."
        )
    }
}
