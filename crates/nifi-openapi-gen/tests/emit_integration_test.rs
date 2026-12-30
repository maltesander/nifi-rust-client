fn load_all_specs() -> Vec<(String, nifi_openapi_gen::ApiSpec)> {
    let specs_dir = nifi_openapi_gen::specs_dir();
    let versions = nifi_openapi_gen::util::discover_spec_versions(&specs_dir);
    nifi_openapi_gen::spec_set::load_specs(&specs_dir, &versions)
}

#[test]
fn enum_coverage_contains_version_info_test() {
    let all_specs = load_all_specs();
    let diffs = nifi_openapi_gen::diff_consecutive(&all_specs);
    let (output, tested_enums) = nifi_openapi_gen::emit_enum_coverage_tests(&all_specs, &diffs);

    assert!(
        !tested_enums.is_empty(),
        "should have tracked tested enum values"
    );
    assert!(
        output.contains("IncludedRegistries"),
        "should reference IncludedRegistries enum"
    );
    assert!(
        output.contains("VersionInfo"),
        "should reference VersionInfo variant"
    );
    assert!(
        output.contains("helpers::server_is_at_least"),
        "should check the server version"
    );
    // The client sends every variant as it is, so there is nothing to reject.
    assert!(output.contains("the value should be accepted"));
}

#[test]
fn field_presence_output_is_valid() {
    let all_specs = load_all_specs();
    let diffs = nifi_openapi_gen::diff_consecutive(&all_specs);
    let output = nifi_openapi_gen::emit_field_presence_tests(&all_specs, &diffs);

    assert!(
        !output.is_empty(),
        "TESTABLE_TYPES has entries, so output should not be empty"
    );
    assert!(
        output.contains("helpers::server_is_at_least"),
        "should check the server version"
    );
    assert!(
        output.contains("get_test_processor_entity"),
        "should reference test flow helper for ProcessorEntity"
    );
    assert!(
        output.contains("get_test_provenance_event"),
        "should reference test flow helper for ProvenanceEventDto"
    );
}

#[test]
fn tested_type_names_matches_testable_types() {
    let names = nifi_openapi_gen::tested_type_names();
    assert!(
        names.contains(&"ProcessorEntity"),
        "should include ProcessorEntity"
    );
    assert!(
        names.contains(&"ProvenanceEventDto"),
        "should include ProvenanceEventDto"
    );
}

#[test]
fn endpoint_availability_contains_added_endpoints() {
    let all_specs = load_all_specs();
    let diffs = nifi_openapi_gen::diff_consecutive(&all_specs);
    let (output, tested_endpoints) =
        nifi_openapi_gen::emit_endpoint_availability_tests(&all_specs, &diffs);

    assert!(
        !tested_endpoints.is_empty(),
        "should have tracked tested endpoints"
    );
    assert!(
        output.contains("UnsupportedEndpoint"),
        "should test UnsupportedEndpoint on older versions"
    );
    assert!(
        output.contains("helpers::server_is_at_least"),
        "should check the server version"
    );
    assert!(
        output.contains("listen_ports") || output.contains("clear_bulletins"),
        "should reference known added endpoints"
    );
}

#[test]
fn query_param_coverage_contains_flow_metrics_strategy() {
    let all_specs = load_all_specs();
    let diffs = nifi_openapi_gen::diff_consecutive(&all_specs);
    let (output, tested_params) =
        nifi_openapi_gen::emit_query_param_coverage_tests(&all_specs, &diffs);

    assert!(
        !tested_params.is_empty(),
        "should have tracked tested query params"
    );
    assert!(
        output.contains("flow_metrics") || output.contains("flowMetrics"),
        "should reference the flow metrics endpoint"
    );
    assert!(
        output.contains("helpers::server_is_at_least"),
        "should check the server version"
    );
    assert!(
        output.contains("UnsupportedQueryParam"),
        "should assert UnsupportedQueryParam on older versions"
    );
}

#[test]
fn integration_coverage_content_not_empty() {
    let all_specs = load_all_specs();
    let diffs = nifi_openapi_gen::diff_consecutive(&all_specs);
    let tested_types = nifi_openapi_gen::tested_type_names();
    let (_, tested_endpoints) =
        nifi_openapi_gen::emit_endpoint_availability_tests(&all_specs, &diffs);
    let (_, tested_enum_values) = nifi_openapi_gen::emit_enum_coverage_tests(&all_specs, &diffs);
    let (_, tested_query_params) =
        nifi_openapi_gen::emit_query_param_coverage_tests(&all_specs, &diffs);
    let output =
        nifi_openapi_gen::docs::integration_coverage::generate_integration_coverage_content(
            &all_specs,
            &diffs,
            &tested_types,
            &tested_endpoints,
            &tested_enum_values,
            &tested_query_params,
        );

    assert!(!output.is_empty(), "coverage content should not be empty");
    assert!(
        output.contains("NiFi versions"),
        "should mention NiFi versions in summary"
    );
    assert!(
        output.contains("tested"),
        "should indicate tested checks in summary"
    );
    assert!(output.contains('✓'), "should mark tested rows with ✓");
}

/// NiFi refuses to export the state of a group with running processors, and other
/// tests run some in the root group at the same time.
#[test]
fn component_state_is_exported_from_an_own_group() {
    let dir = nifi_openapi_gen::specs_dir();
    let versions = nifi_openapi_gen::util::discover_spec_versions(&dir);
    let specs = nifi_openapi_gen::spec_set::load_specs(&dir, &versions);
    let diffs = nifi_openapi_gen::diff_consecutive(&specs);
    let (tests, _) = nifi_openapi_gen::emit_query_param_coverage_tests(&specs, &diffs);
    let name = "async fn param_processgroups_export_process_group_include_component_state";
    let test = &tests[tests.find(name).unwrap()..];
    let newer = &test[..test.find("} else {").unwrap()];
    assert!(
        newer.contains("helpers::create_temp_process_group("),
        "{newer}"
    );
    assert!(
        newer.contains("helpers::delete_temp_process_group("),
        "{newer}"
    );
    assert!(!newer.contains("\"root\""), "{newer}");
}
