use super::common::version_test;
use super::overrides::lookup_field_presence_override;
use crate::diff::VersionDiff;
use crate::parser::ApiSpec;
use crate::util::camel_to_snake;

/// Mapping of type names to integration test fetch expressions.
/// Each entry: (type_name, fetch_expr, field_access_prefix)
///
/// The fetch_expression must return the type or a container holding it.
/// field_access_prefix navigates from the fetch result to the type instance.
///
/// Only types that can be obtained from the test flow are listed here.
/// The test flow is a GenerateFlowFile → LogAttribute pipeline set up by
/// `helpers::ensure_test_flow`.
const TESTABLE_TYPES: &[(&str, &str, &str)] = &[
    (
        "ProcessorEntity",
        "helpers::get_test_processor_entity(&client).await",
        "item.",
    ),
    (
        "ProvenanceEventDto",
        "helpers::get_test_provenance_event(&client).await",
        "item.",
    ),
];

/// Returns the type names that have entries in TESTABLE_TYPES.
/// Used by the integration coverage doc generator to annotate which
/// field-presence checks have actual test coverage.
pub fn tested_type_names() -> Vec<&'static str> {
    TESTABLE_TYPES.iter().map(|(name, _, _)| *name).collect()
}

/// Generates integration tests verifying fields added in a version are `Some`
/// from that version on and `None` on older versions.
pub fn emit_field_presence_tests(all_specs: &[(String, ApiSpec)], diffs: &[VersionDiff]) -> String {
    if all_specs.is_empty() || diffs.is_empty() {
        return String::new();
    }

    let mut tests: Vec<String> = Vec::new();

    for diff in diffs {
        for tc in &diff.types.changed {
            if tc.added_fields.is_empty() {
                continue;
            }

            let Some((_type_name, fetch_expr, field_prefix)) =
                TESTABLE_TYPES.iter().find(|(name, _, _)| *name == tc.name)
            else {
                continue;
            };

            for field in &tc.added_fields {
                let snake_field = camel_to_snake(field);
                let name = format!("field_{}_{}", tc.name.to_lowercase(), snake_field);
                let newer = match lookup_field_presence_override(&tc.name, &snake_field) {
                    Some(ov) => format!(
                        "// Not checked, see the overrides in the generator: {}",
                        ov.reason
                    ),
                    None => format!(
                        "let item = {fetch_expr};\n        \
                         assert!({field_prefix}{snake_field}.is_some());"
                    ),
                };
                let older = format!(
                    "let item = {fetch_expr};\n        \
                     assert!({field_prefix}{snake_field}.is_none());"
                );
                tests.push(version_test(&name, &diff.to, &newer, &older));
            }
        }
    }

    tests.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{EndpointDiff, TypeChanges, TypesDiff, VersionDiff};
    use crate::parser::ApiSpec;

    fn empty_spec() -> ApiSpec {
        ApiSpec {
            tags: vec![],
            all_types: vec![],
        }
    }

    #[test]
    fn empty_inputs_returns_empty_string() {
        let result = emit_field_presence_tests(&[], &[]);
        assert_eq!(result, "");
    }

    #[test]
    fn no_matching_types_returns_empty_string() {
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
                changed: vec![TypeChanges {
                    name: "UnknownType".to_string(),
                    added_fields: vec!["some_field".to_string()],
                    removed_fields: vec![],
                    changed_fields: vec![],
                    added_variants: vec![],
                    removed_variants: vec![],
                }],
            },
        }];
        let result = emit_field_presence_tests(&specs, &diffs);
        assert_eq!(result, "");
    }

    #[test]
    fn generates_tests_for_testable_type() {
        let specs = vec![
            ("2.6.0".to_string(), empty_spec()),
            ("2.7.2".to_string(), empty_spec()),
            ("2.8.0".to_string(), empty_spec()),
        ];
        let diffs = vec![VersionDiff {
            from: "2.6.0".to_string(),
            to: "2.7.2".to_string(),
            endpoints: EndpointDiff {
                added: vec![],
                removed: vec![],
                changed: vec![],
            },
            types: TypesDiff {
                added: vec![],
                removed: vec![],
                changed: vec![TypeChanges {
                    name: "ProcessorEntity".to_string(),
                    added_fields: vec!["physicalState".to_string()],
                    removed_fields: vec![],
                    changed_fields: vec![],
                    added_variants: vec![],
                    removed_variants: vec![],
                }],
            },
        }];
        let result = emit_field_presence_tests(&specs, &diffs);
        assert!(result.contains("fn field_processorentity_physical_state("));
        assert!(result.contains("(2, 7)"));
        let (newer, older) = result.split_once("} else {").unwrap();
        assert!(newer.contains("item.physical_state.is_some()"), "{newer}");
        assert!(older.contains("item.physical_state.is_none()"), "{older}");
    }

    #[test]
    fn tested_type_names_returns_all() {
        let names = tested_type_names();
        assert!(names.contains(&"ProcessorEntity"));
        assert!(names.contains(&"ProvenanceEventDto"));
    }

    #[test]
    fn overridden_field_omits_positive_test_but_keeps_negative() {
        let specs = vec![
            ("2.8.0".to_string(), empty_spec()),
            ("2.9.0".to_string(), empty_spec()),
        ];
        let diffs = vec![VersionDiff {
            from: "2.8.0".to_string(),
            to: "2.9.0".to_string(),
            endpoints: EndpointDiff {
                added: vec![],
                removed: vec![],
                changed: vec![],
            },
            types: TypesDiff {
                added: vec![],
                removed: vec![],
                changed: vec![TypeChanges {
                    name: "ProvenanceEventDto".to_string(),
                    added_fields: vec!["connector_id".to_string()],
                    removed_fields: vec![],
                    changed_fields: vec![],
                    added_variants: vec![],
                    removed_variants: vec![],
                }],
            },
        }];
        let result = emit_field_presence_tests(&specs, &diffs);
        let (newer, older) = result.split_once("} else {").unwrap();
        assert!(
            newer.contains("// Not checked, see the overrides"),
            "{newer}"
        );
        assert!(!newer.contains("assert!"), "{newer}");
        assert!(older.contains("item.connector_id.is_none()"), "{older}");
    }
}
