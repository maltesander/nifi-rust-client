use std::collections::HashSet;

use super::common::{call_args, version_test};
use super::overrides::QUERY_PARAM_OVERRIDES;
use crate::diff::VersionDiff;
use crate::parser::{ApiSpec, QueryParamType};
use crate::util::{capitalize_first, wire_to_pascal};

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

                let param_arg = param_sample_arg(qp);
                let call_args = call_args(endpoint, Some((&qp.rust_name, &param_arg)));
                let call = format!(
                    "client.{accessor}.{fn_name}({call_args}).await",
                    fn_name = endpoint.fn_name
                );
                let needs_own_group = QUERY_PARAM_OVERRIDES
                    .iter()
                    .any(|o| o.path == endpoint.path && o.param == qp.name);
                let newer = if needs_own_group {
                    let call = call.replace("\"root\"", "&group");
                    format!(
                        r#"let (group, version) =
            helpers::create_temp_process_group(&client, "nifi_rust_client_test__param").await;
        let result = {call};
        helpers::delete_temp_process_group(&client, &group, version).await;
        result.expect("the param should be accepted");"#
                    )
                } else {
                    format!("{call}.expect(\"the param should be accepted\");")
                };
                let older = format!(
                    r#"let err = {call}.unwrap_err();
        assert!(
            matches!(err, nifi_rust_client::NifiError::UnsupportedQueryParam {{ .. }}),
            "expected UnsupportedQueryParam, got: {{err:?}}"
        );"#
                );
                tests.push(version_test(&base_name, &diff.to, &newer, &older));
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

/// The `Some(...)` sample argument for a query param. No catch-all, so that a new `QueryParamType` variant fails to compile here.
fn param_sample_arg(qp: &crate::parser::QueryParam) -> String {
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
            format!("Some(nifi_rust_client::types::{enum_type_name}::{first_variant})")
        }
        QueryParamType::Str => "Some(\"test-value\")".to_string(),
        QueryParamType::Bool => "Some(true)".to_string(),
        QueryParamType::I32 | QueryParamType::I64 => "Some(1)".to_string(),
        QueryParamType::F64 => "Some(1.0)".to_string(),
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
            param_sample_arg(&qp(QueryParamType::Str)),
            "Some(\"test-value\")"
        );
        assert_eq!(param_sample_arg(&qp(QueryParamType::Bool)), "Some(true)");
        assert_eq!(param_sample_arg(&qp(QueryParamType::I32)), "Some(1)");
        assert_eq!(param_sample_arg(&qp(QueryParamType::I64)), "Some(1)");
        assert_eq!(param_sample_arg(&qp(QueryParamType::F64)), "Some(1.0)");

        let arg = param_sample_arg(&QueryParam {
            enum_type_name: Some("DiagnosticLevel".to_string()),
            ..qp(QueryParamType::Enum(vec!["BASIC".to_string()]))
        });
        assert_eq!(arg, "Some(nifi_rust_client::types::DiagnosticLevel::Basic)");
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
