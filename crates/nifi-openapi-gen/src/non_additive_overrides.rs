//! Human-approved exceptions to the non-additive-change detector.
//!
//! Entries live in [`NonAdditiveOverrides::approved`]. Add one only in
//! response to a real non-additive panic, after a human has verified that
//! the change is safe to absorb into the canonical superset. Each entry
//! carries a `reason` that the generator prints on every run, so accepted
//! deviations stay visible.
//!
//! Each entry covers one rule at one location. There is no way to disable the
//! detector as a whole.

use crate::non_additive_detector::NonAdditiveChange;
use crate::parser::HttpMethod;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NonAdditiveOverride {
    EndpointRemoved {
        method: HttpMethod,
        path: String,
        reason: String,
        /// Name of the method, field or parameter that took over, for the docs.
        replaced_by: Option<String>,
    },
    TypeRemoved {
        type_name: String,
        reason: String,
    },
    FieldRemoved {
        type_name: String,
        field: String,
        reason: String,
        /// Name of the method, field or parameter that took over, for the docs.
        replaced_by: Option<String>,
    },
    FieldTypeChanged {
        type_name: String,
        field: String,
        reason: String,
    },
    EnumVariantRemoved {
        enum_name: String,
        variant: String,
        reason: String,
    },
    TypeKindChanged {
        type_name: String,
        reason: String,
    },
    EndpointTagChanged {
        method: HttpMethod,
        path: String,
        reason: String,
    },
    QueryParamRemoved {
        method: HttpMethod,
        path: String,
        param: String,
        reason: String,
        /// Name of the method, field or parameter that took over, for the docs.
        replaced_by: Option<String>,
    },
    ParamChanged {
        method: HttpMethod,
        path: String,
        /// Location and name, for example `query verbose`.
        param: String,
        reason: String,
    },
    RequestTypeChanged {
        method: HttpMethod,
        path: String,
        reason: String,
    },
    ResponseTypeChanged {
        method: HttpMethod,
        path: String,
        reason: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct NonAdditiveOverrides {
    entries: Vec<NonAdditiveOverride>,
}

impl NonAdditiveOverrides {
    pub fn empty() -> Self {
        Self::default()
    }

    /// The exceptions approved for the specs committed in this repository.
    pub fn approved() -> Self {
        Self {
            entries: vec![NonAdditiveOverride::TypeRemoved {
                type_name: "StreamingOutput".to_string(),
                reason: "2.13.0 inlines this empty marker schema as `type: object`. It only \
                         described binary response bodies, which are emitted as bytes."
                    .to_string(),
            }],
        }
    }

    pub fn allow(&mut self, entry: NonAdditiveOverride) {
        self.entries.push(entry);
    }

    /// Returns `true` if any override silences the given change.
    pub fn allows(&self, change: &NonAdditiveChange) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.same_change_as(&change.to_override("")))
    }

    pub fn iter(&self) -> impl Iterator<Item = &NonAdditiveOverride> {
        self.entries.iter()
    }
}

impl NonAdditiveOverride {
    /// The entry as Rust source, ready to paste into
    /// [`NonAdditiveOverrides::approved`].
    pub(crate) fn as_source(&self) -> String {
        format!("NonAdditiveOverride::{self:#?}")
            .replace("method: ", "method: HttpMethod::")
            .replace("\",\n", "\".to_string(),\n")
    }

    /// Whether both entries are about the same change. Ignores the reason and the
    /// replacement, which only explain it.
    fn same_change_as(&self, other: &Self) -> bool {
        self.clone().without_explanation() == other.clone().without_explanation()
    }

    fn without_explanation(mut self) -> Self {
        match &mut self {
            Self::EndpointRemoved {
                reason,
                replaced_by,
                ..
            }
            | Self::FieldRemoved {
                reason,
                replaced_by,
                ..
            }
            | Self::QueryParamRemoved {
                reason,
                replaced_by,
                ..
            } => {
                reason.clear();
                *replaced_by = None;
            }
            Self::TypeRemoved { reason, .. }
            | Self::FieldTypeChanged { reason, .. }
            | Self::EnumVariantRemoved { reason, .. }
            | Self::TypeKindChanged { reason, .. }
            | Self::EndpointTagChanged { reason, .. }
            | Self::ParamChanged { reason, .. }
            | Self::RequestTypeChanged { reason, .. }
            | Self::ResponseTypeChanged { reason, .. } => reason.clear(),
        }
        self
    }

    pub fn reason(&self) -> &str {
        match self {
            Self::EndpointRemoved { reason, .. }
            | Self::TypeRemoved { reason, .. }
            | Self::FieldRemoved { reason, .. }
            | Self::FieldTypeChanged { reason, .. }
            | Self::EnumVariantRemoved { reason, .. }
            | Self::TypeKindChanged { reason, .. }
            | Self::EndpointTagChanged { reason, .. }
            | Self::QueryParamRemoved { reason, .. }
            | Self::ParamChanged { reason, .. }
            | Self::RequestTypeChanged { reason, .. }
            | Self::ResponseTypeChanged { reason, .. } => reason,
        }
    }
}

impl std::fmt::Display for NonAdditiveOverride {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EndpointRemoved { method, path, .. } => {
                write!(f, "EndpointRemoved {} {path}", method.as_str())
            }
            Self::TypeRemoved { type_name, .. } => write!(f, "TypeRemoved {type_name}"),
            Self::FieldRemoved {
                type_name, field, ..
            } => write!(f, "FieldRemoved {type_name}.{field}"),
            Self::FieldTypeChanged {
                type_name, field, ..
            } => write!(f, "FieldTypeChanged {type_name}.{field}"),
            Self::EnumVariantRemoved {
                enum_name, variant, ..
            } => write!(f, "EnumVariantRemoved {enum_name}.{variant}"),
            Self::TypeKindChanged { type_name, .. } => write!(f, "TypeKindChanged {type_name}"),
            Self::EndpointTagChanged { method, path, .. } => {
                write!(f, "EndpointTagChanged {} {path}", method.as_str())
            }
            Self::QueryParamRemoved {
                method,
                path,
                param,
                ..
            } => write!(f, "QueryParamRemoved {} {path} {param}", method.as_str()),
            Self::ParamChanged {
                method,
                path,
                param,
                ..
            } => write!(f, "ParamChanged {} {path} {param}", method.as_str()),
            Self::RequestTypeChanged { method, path, .. } => {
                write!(f, "RequestTypeChanged {} {path}", method.as_str())
            }
            Self::ResponseTypeChanged { method, path, .. } => {
                write!(f, "ResponseTypeChanged {} {path}", method.as_str())
            }
        }
    }
}
