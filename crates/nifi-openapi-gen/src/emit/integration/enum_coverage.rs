use std::collections::HashSet;

use super::common::{call_args, version_test};
use crate::diff::VersionDiff;
use crate::parser::ApiSpec;
use crate::util::{capitalize_first, wire_to_pascal};

/// Generates integration tests verifying enum query-param values are accepted
/// from their origin version on.
///
/// The client sends a value without checking it against the server version. So
/// there is nothing to test on older versions.
///
/// Returns `(generated_code, tested_keys)` where tested_keys contains
/// `"{TypeName}::{Variant}"` strings for each enum value that got tests.
pub fn emit_enum_coverage_tests(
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
            for param_change in &ep_change.changed_params {
                if param_change.added_enum_values.is_empty() {
                    continue;
                }

                // Look up the endpoint in the "to" spec.
                let ep_info = to_spec.find_endpoint(&ep_change.method, &ep_change.path);
                let (endpoint, tag_group) = match ep_info {
                    Some(info) => info,
                    None => continue,
                };

                // Find the query param that has the enum type.
                let qp = match endpoint
                    .query_params
                    .iter()
                    .find(|qp| qp.name == param_change.name)
                {
                    Some(qp) => qp,
                    None => continue,
                };

                let enum_type_name = match &qp.enum_type_name {
                    Some(name) => name.clone(),
                    None => {
                        // Derive it from the param name (capitalize first char).
                        capitalize_first(&qp.name)
                    }
                };

                let accessor = format!("{}()", tag_group.accessor_fn);

                for wire_value in &param_change.added_enum_values {
                    let variant = wire_to_pascal(wire_value);
                    let type_lower = enum_type_name.to_lowercase();
                    let variant_lower = variant.to_lowercase();
                    let base_name = format!("enum_{type_lower}_{variant_lower}");

                    let enum_arg =
                        format!("Some(nifi_rust_client::types::{enum_type_name}::{variant})");
                    let call_args = call_args(endpoint, Some((&qp.rust_name, &enum_arg)));
                    let newer = format!(
                        "client.{accessor}.{fn_name}({call_args}).await\
                         .expect(\"the value should be accepted\");",
                        fn_name = endpoint.fn_name,
                    );
                    let older = "// The client does not check values.";
                    tests.push(version_test(&base_name, &diff.to, &newer, older));
                    tested.insert(format!("{enum_type_name}::{variant}"));
                }
            }
        }
    }

    (tests.join("\n\n"), tested)
}

// ─── Private helpers ──────────────────────────────────────────────────────────

/// Collect the set of tested enum value keys without generating code.
pub fn collect_enum_metadata(
    all_specs: &[(String, ApiSpec)],
    diffs: &[VersionDiff],
) -> HashSet<String> {
    let (_, tested) = emit_enum_coverage_tests(all_specs, diffs);
    tested
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ApiSpec;

    fn empty_spec() -> ApiSpec {
        ApiSpec {
            tags: vec![],
            all_types: vec![],
        }
    }

    #[test]
    fn empty_inputs_returns_empty_string() {
        let (result, tested) = emit_enum_coverage_tests(&[], &[]);
        assert_eq!(result, "");
        assert!(tested.is_empty());
    }

    #[test]
    fn no_changed_params_returns_empty_string() {
        use crate::diff::{EndpointDiff, TypesDiff, VersionDiff};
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
        let (result, tested) = emit_enum_coverage_tests(&specs, &diffs);
        assert_eq!(result, "");
        assert!(tested.is_empty());
    }
}
