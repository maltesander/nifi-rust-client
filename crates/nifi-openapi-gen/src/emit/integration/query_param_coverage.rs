use std::collections::HashSet;

use super::common::{call_args, older_versions_cfg};
use crate::diff::VersionDiff;
use crate::parser::{ApiSpec, QueryParamType};
use crate::util::{capitalize_first, version_to_feature, wire_to_pascal};

/// Generates integration tests verifying added query params are passed on
/// supporting versions and rejected (`UnsupportedQueryParam`) on older
/// versions. Passing `Some(value)` on a version without the param returns that
/// error before any request is sent.
///
/// Returns `(generated_code, tested_keys)` where tested_keys contains
/// `"{METHOD} {path} {param_name}"` strings for each query param that got tests.
pub fn emit_query_param_coverage_tests(
    all_specs: &[(String, ApiSpec)],
    diffs: &[VersionDiff],
) -> (String, HashSet<String>) {
    if all_specs.is_empty() || diffs.is_empty() {
        return (String::new(), HashSet::new());
    }

    let mut tests: Vec<String> = Vec::new();
    let mut tested: HashSet<String> = HashSet::new();

    for diff in diffs {
        let to_feature = version_to_feature(&diff.to);

        let negative_cfg = older_versions_cfg(all_specs, &diff.to);

        // Find the "to" spec so we can look up endpoint metadata.
        let to_spec = match all_specs.iter().find(|(v, _)| v == &diff.to) {
            Some((_, spec)) => spec,
            None => continue,
        };

        for ep_change in &diff.endpoints.changed {
            if ep_change.added_params.is_empty() {
                continue;
            }

            // Look up the endpoint in the "to" spec.
            let ep_info = to_spec.find_endpoint(&ep_change.method, &ep_change.path);
            let (endpoint, tag_group) = match ep_info {
                Some(info) => info,
                None => continue,
            };

            for added_param in &ep_change.added_params {
                let param_name = &added_param.name;
                // Look up the query param metadata by its camelCase name.
                let qp = match endpoint
                    .query_params
                    .iter()
                    .find(|qp| &qp.name == param_name)
                {
                    Some(qp) => qp,
                    None => continue,
                };

                let accessor = format!("{}()", tag_group.accessor_fn);
                let base_name = format!(
                    "param_{tag}_{fn_name}_{rust_name}",
                    tag = tag_group.accessor_fn,
                    fn_name = endpoint.fn_name,
                    rust_name = qp.rust_name,
                );

                // Build the argument expression for the target param.
                let (param_arg, extra_use) = param_sample_arg(qp);

                let call_args = call_args(endpoint, Some((&qp.rust_name, &param_arg)));

                // Extra use statement line (if any).
                let use_type_line = extra_use
                    .as_deref()
                    .map(|s| format!("    {s}\n"))
                    .unwrap_or_default();

                // Positive test: param accepted on the version that added it.
                let accepted_test = format!(
                    r#"#[cfg(feature = "{to_feature}")]
#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn {base_name}_accepted() {{
{use_type_line}
    let client = helpers::dynamic_logged_in_client().await;
    let result = client.{accessor}.{fn_name}({call_args}).await;
    assert!(result.is_ok(), "expected param {param_name} to be accepted, got: {{:?}}", result.unwrap_err());
}}"#,
                    to_feature = to_feature,
                    base_name = base_name,
                    use_type_line = use_type_line,
                    accessor = accessor,
                    fn_name = endpoint.fn_name,
                    call_args = call_args,
                    param_name = param_name,
                );

                // Negative test: the client rejects the param on older versions.
                let errors_test = format!(
                    r#"#[cfg({negative_cfg})]
#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn {base_name}_errors_on_older() {{
{use_type_line}
    let client = helpers::dynamic_logged_in_client().await;
    let result = client.{accessor}.{fn_name}({call_args}).await;
    let err = result.unwrap_err();
    assert!(
        matches!(err, nifi_rust_client::NifiError::UnsupportedQueryParam {{ .. }}),
        "expected UnsupportedQueryParam for param '{param_name}' on older version, got: {{err:?}}"
    );
}}"#,
                    negative_cfg = negative_cfg,
                    base_name = base_name,
                    use_type_line = use_type_line,
                    accessor = accessor,
                    fn_name = endpoint.fn_name,
                    call_args = call_args,
                    param_name = param_name,
                );

                tests.push(accepted_test);
                tests.push(errors_test);
                tested.insert(format!(
                    "{} {} {param_name}",
                    ep_change.method.as_str(),
                    ep_change.path
                ));
            }
        }
    }

    (tests.join("\n\n"), tested)
}

// ─── Private helpers ──────────────────────────────────────────────────────────

/// Collect the set of tested query param keys without generating code.
pub fn collect_query_param_metadata(
    all_specs: &[(String, ApiSpec)],
    diffs: &[VersionDiff],
) -> HashSet<String> {
    let (_, tested) = emit_query_param_coverage_tests(all_specs, diffs);
    tested
}

/// Build the `Some(...)` sample argument (and optional `use` statement) for a
/// query param in the generated coverage test. No catch-all, so
/// that a new `QueryParamType` variant fails to compile here.
fn param_sample_arg(qp: &crate::parser::QueryParam) -> (String, Option<String>) {
    match &qp.ty {
        QueryParamType::Enum(variants) => {
            let enum_type_name = qp
                .enum_type_name
                .clone()
                .unwrap_or_else(|| capitalize_first(&qp.name));
            let first_variant = variants
                .first()
                .map(|v| wire_to_pascal(v))
                .unwrap_or_else(|| "Unknown".to_string());
            let arg = format!("Some({enum_type_name}::{first_variant})");
            let use_stmt = format!("use nifi_rust_client::dynamic::types::{enum_type_name};");
            (arg, Some(use_stmt))
        }
        QueryParamType::Str => ("Some(\"test-value\")".to_string(), None),
        QueryParamType::Bool => ("Some(true)".to_string(), None),
        QueryParamType::I32 | QueryParamType::I64 => ("Some(1)".to_string(), None),
        QueryParamType::F64 => ("Some(1.0)".to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{EndpointDiff, TypesDiff, VersionDiff};
    use crate::parser::{ApiSpec, QueryParam};

    fn qp(ty: QueryParamType) -> QueryParam {
        QueryParam {
            name: "includeComponentState".to_string(),
            rust_name: "include_component_state".to_string(),
            ty,
            required: false,
            doc: None,
            enum_type_name: None,
        }
    }

    #[test]
    fn param_sample_arg_is_typed_per_query_param_type() {
        assert_eq!(
            param_sample_arg(&qp(QueryParamType::Str)).0,
            "Some(\"test-value\")"
        );
        assert_eq!(param_sample_arg(&qp(QueryParamType::Bool)).0, "Some(true)");
        assert_eq!(param_sample_arg(&qp(QueryParamType::I32)).0, "Some(1)");
        assert_eq!(param_sample_arg(&qp(QueryParamType::I64)).0, "Some(1)");
        assert_eq!(param_sample_arg(&qp(QueryParamType::F64)).0, "Some(1.0)");

        let (arg, use_stmt) = param_sample_arg(&QueryParam {
            enum_type_name: Some("DiagnosticLevel".to_string()),
            ..qp(QueryParamType::Enum(vec!["BASIC".to_string()]))
        });
        assert_eq!(arg, "Some(DiagnosticLevel::Basic)");
        assert_eq!(
            use_stmt.as_deref(),
            Some("use nifi_rust_client::dynamic::types::DiagnosticLevel;")
        );
    }

    fn empty_spec() -> ApiSpec {
        ApiSpec {
            tags: vec![],
            all_types: vec![],
        }
    }

    #[test]
    fn empty_inputs_returns_empty_string() {
        let (result, tested) = emit_query_param_coverage_tests(&[], &[]);
        assert_eq!(result, "");
        assert!(tested.is_empty());
    }

    #[test]
    fn no_changed_endpoints_returns_empty_string() {
        let specs = vec![
            ("2.7.2".to_string(), empty_spec()),
            ("2.8.0".to_string(), empty_spec()),
        ];
        let diffs = vec![VersionDiff {
            from: "2.7.2".to_string(),
            to: "2.8.0".to_string(),
            endpoints: EndpointDiff {
                added: vec![],
                removed: vec![],
                changed: vec![],
            },
            types: TypesDiff {
                added: vec![],
                removed: vec![],
                changed: vec![],
            },
        }];
        let (result, tested) = emit_query_param_coverage_tests(&specs, &diffs);
        assert_eq!(result, "");
        assert!(tested.is_empty());
    }
}
