use nifi_openapi_gen::canonical::{CanonicalSpec, canonicalize, canonicalize_or_panic};
use nifi_openapi_gen::content_type::ResponseBodyKind;
use nifi_openapi_gen::non_additive_detector::{NonAdditiveChange, check};
use nifi_openapi_gen::non_additive_overrides::{NonAdditiveOverride, NonAdditiveOverrides};
use nifi_openapi_gen::parser::{
    ApiSpec, Endpoint, Field, FieldType, HeaderParam, HttpMethod, QueryParam, QueryParamType,
    RequestBodyKind, TagGroup, TypeDef, TypeKind, load,
};
use nifi_openapi_gen::util::discover_spec_versions;

#[test]
fn detector_on_empty_canonical_returns_empty() {
    let canonical = CanonicalSpec::new();
    let spec = ApiSpec {
        tags: vec![],
        all_types: vec![],
    };
    let changes: Vec<NonAdditiveChange> = check(&canonical, "2.6.0", &spec);
    assert!(changes.is_empty());
}

fn make_endpoint(method: HttpMethod, path: &str, op_id: &str) -> Endpoint {
    Endpoint {
        method,
        path: path.to_string(),
        fn_name: "stub".to_string(),
        raw_operation_id: op_id.to_string(),
        doc: None,
        description: None,
        path_params: vec![],
        request_type: None,
        body_kind: None,
        body_doc: None,
        multipart_fields: Vec::new(),
        response_type: None,
        response_inner: None,
        response_field: None,
        response_kind: ResponseBodyKind::Empty,
        query_params: vec![],
        header_params: vec![],
        success_responses: vec![],
        error_responses: vec![],
        security: None,
    }
}

fn make_spec_with_endpoints(eps: Vec<Endpoint>) -> ApiSpec {
    ApiSpec {
        tags: vec![TagGroup {
            tag: "Flow".to_string(),
            struct_name: "Flow".to_string(),
            module_name: "flow".to_string(),
            accessor_fn: "flow".to_string(),
            types: vec![],
            endpoints: eps,
        }],
        all_types: vec![],
    }
}

#[test]
fn detects_endpoint_removed_in_next_version() {
    let spec_a = make_spec_with_endpoints(vec![make_endpoint(
        HttpMethod::Get,
        "/flow/about",
        "getAboutInfo",
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_endpoints(vec![]);
    let changes = check(&canonical, "2.7.2", &spec_b);

    assert_eq!(changes.len(), 1);
    match &changes[0] {
        NonAdditiveChange::EndpointRemoved {
            method,
            path,
            previous_versions,
            missing_in,
        } => {
            assert_eq!(*method, HttpMethod::Get);
            assert_eq!(path, "/flow/about");
            assert_eq!(previous_versions, &vec!["2.6.0".to_string()]);
            assert_eq!(missing_in, "2.7.2");
        }
        other => panic!("expected EndpointRemoved, got {other:?}"),
    }
}

fn make_field(name: &str, ty: FieldType) -> Field {
    Field {
        rust_name: name.to_string(),
        serde_name: name.to_string(),
        ty,
        doc: None,
        read_only: false,
        deprecated: false,
    }
}

fn make_type(name: &str, fields: Vec<Field>) -> TypeDef {
    TypeDef {
        name: name.to_string(),
        kind: TypeKind::Dto,
        fields,
        doc: None,
    }
}

fn make_spec_with_types(types: Vec<TypeDef>) -> ApiSpec {
    ApiSpec {
        tags: vec![],
        all_types: types,
    }
}

#[test]
fn does_not_report_added_endpoint() {
    let spec_a = make_spec_with_endpoints(vec![make_endpoint(
        HttpMethod::Get,
        "/flow/about",
        "getAboutInfo",
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_endpoints(vec![
        make_endpoint(HttpMethod::Get, "/flow/about", "getAboutInfo"),
        make_endpoint(HttpMethod::Get, "/connectors", "listConnectors"),
    ]);
    let changes = check(&canonical, "2.9.0", &spec_b);
    assert!(changes.is_empty());
}

#[test]
fn detects_type_removed_in_next_version() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![]);
    let changes = check(&canonical, "2.7.2", &spec_b);

    assert_eq!(changes.len(), 1);
    match &changes[0] {
        NonAdditiveChange::TypeRemoved {
            type_name,
            previous_versions,
            missing_in,
        } => {
            assert_eq!(type_name, "AboutDto");
            assert_eq!(previous_versions, &vec!["2.6.0".to_string()]);
            assert_eq!(missing_in, "2.7.2");
        }
        other => panic!("expected TypeRemoved, got {other:?}"),
    }
}

#[test]
fn detects_field_removed_from_existing_type() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![
            make_field("title", FieldType::Str),
            make_field("build_tag", FieldType::Str),
        ],
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    let changes = check(&canonical, "2.7.2", &spec_b);

    assert_eq!(changes.len(), 1);
    match &changes[0] {
        NonAdditiveChange::FieldRemoved {
            type_name,
            field,
            previous_versions,
            missing_in,
        } => {
            assert_eq!(type_name, "AboutDto");
            assert_eq!(field, "build_tag");
            assert_eq!(previous_versions, &vec!["2.6.0".to_string()]);
            assert_eq!(missing_in, "2.7.2");
        }
        other => panic!("expected FieldRemoved, got {other:?}"),
    }
}

#[test]
fn type_removed_suppresses_field_removed_for_same_type() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![]);
    let changes = check(&canonical, "2.7.2", &spec_b);

    // Only one TypeRemoved; no dangling FieldRemoved for AboutDto.title.
    assert_eq!(changes.len(), 1);
    assert!(matches!(changes[0], NonAdditiveChange::TypeRemoved { .. }));
}

#[test]
fn detects_field_type_changed_in_next_version() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("build_revision", FieldType::Str)],
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("build_revision", FieldType::I64)],
    )]);
    let changes = check(&canonical, "2.7.2", &spec_b);

    assert_eq!(changes.len(), 1);
    match &changes[0] {
        NonAdditiveChange::FieldTypeChanged {
            type_name,
            field,
            from,
            to,
            previous_versions,
            changed_in,
        } => {
            assert_eq!(type_name, "AboutDto");
            assert_eq!(field, "build_revision");
            assert_eq!(*from, FieldType::Str);
            assert_eq!(*to, FieldType::I64);
            assert_eq!(previous_versions, &vec!["2.6.0".to_string()]);
            assert_eq!(changed_in, "2.7.2");
        }
        other => panic!("expected FieldTypeChanged, got {other:?}"),
    }
}

#[test]
fn same_field_type_is_not_reported() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    let changes = check(&canonical, "2.7.2", &spec_b);
    assert!(changes.is_empty());
}

fn make_enum_type(name: &str, variants: Vec<&str>) -> TypeDef {
    TypeDef {
        name: name.to_string(),
        kind: TypeKind::StringEnum(variants.into_iter().map(String::from).collect()),
        fields: vec![],
        doc: None,
    }
}

#[test]
fn detects_enum_variant_removed() {
    let spec_a = make_spec_with_types(vec![make_enum_type(
        "ComponentType",
        vec!["PROCESSOR", "CONTROLLER_SERVICE"],
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![make_enum_type("ComponentType", vec!["PROCESSOR"])]);
    let changes = check(&canonical, "2.7.2", &spec_b);

    assert_eq!(changes.len(), 1);
    match &changes[0] {
        NonAdditiveChange::EnumVariantRemoved {
            enum_name,
            variant,
            previous_versions,
            missing_in,
        } => {
            assert_eq!(enum_name, "ComponentType");
            assert_eq!(variant, "CONTROLLER_SERVICE");
            assert_eq!(previous_versions, &vec!["2.6.0".to_string()]);
            assert_eq!(missing_in, "2.7.2");
        }
        other => panic!("expected EnumVariantRemoved, got {other:?}"),
    }
}

#[test]
fn added_enum_variant_is_not_reported() {
    let spec_a = make_spec_with_types(vec![make_enum_type("ComponentType", vec!["PROCESSOR"])]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![make_enum_type(
        "ComponentType",
        vec!["PROCESSOR", "CONNECTOR"],
    )]);
    let changes = check(&canonical, "2.9.0", &spec_b);
    assert!(changes.is_empty());
}

#[test]
fn overrides_silence_matching_change() {
    let change = NonAdditiveChange::FieldRemoved {
        type_name: "AboutDto".to_string(),
        field: "build_tag".to_string(),
        previous_versions: vec!["2.6.0".to_string()],
        missing_in: "2.7.2".to_string(),
    };

    let empty = NonAdditiveOverrides::empty();
    assert!(!empty.allows(&change));

    let mut overrides = NonAdditiveOverrides::empty();
    overrides.allow(NonAdditiveOverride::FieldRemoved {
        type_name: "AboutDto".to_string(),
        field: "build_tag".to_string(),
        reason: "field was deprecated in 2.7 and server stopped sending it".to_string(),
        replaced_by: None,
    });
    assert!(overrides.allows(&change));
}

#[test]
fn overrides_do_not_match_different_location() {
    let change = NonAdditiveChange::FieldRemoved {
        type_name: "AboutDto".to_string(),
        field: "build_tag".to_string(),
        previous_versions: vec!["2.6.0".to_string()],
        missing_in: "2.7.2".to_string(),
    };

    let mut overrides = NonAdditiveOverrides::empty();
    overrides.allow(NonAdditiveOverride::FieldRemoved {
        type_name: "AboutDto".to_string(),
        field: "some_other_field".to_string(),
        reason: "unrelated".to_string(),
        replaced_by: None,
    });
    assert!(!overrides.allows(&change));
}

#[test]
fn approved_overrides_cover_only_the_listed_type() {
    let removed = |name: &str| NonAdditiveChange::TypeRemoved {
        type_name: name.to_string(),
        previous_versions: vec!["2.12.0".to_string()],
        missing_in: "2.13.0".to_string(),
    };

    let approved = NonAdditiveOverrides::approved();
    assert!(approved.allows(&removed("StreamingOutput")));
    assert!(!approved.allows(&removed("AboutDto")));
    assert!(approved.iter().all(|o| !o.reason().is_empty()));
}

#[test]
fn panic_message_for_field_removed_mentions_rule_and_location() {
    let change = NonAdditiveChange::FieldRemoved {
        type_name: "AboutDto".to_string(),
        field: "build_tag".to_string(),
        previous_versions: vec!["2.6.0".to_string(), "2.7.2".to_string()],
        missing_in: "2.8.0".to_string(),
    };
    let msg = change.panic_message("specs/2.8.0/nifi-api.json");
    assert!(msg.contains("FieldRemoved"));
    assert!(msg.contains("AboutDto.build_tag"));
    assert!(msg.contains("2.6.0, 2.7.2"));
    assert!(msg.contains("2.8.0"));
    assert!(msg.contains("specs/2.8.0/nifi-api.json"));
    assert!(msg.contains("non_additive_overrides.rs"));
}

#[test]
fn canonicalize_or_panic_passes_on_additive_chain() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    let spec_b = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![
            make_field("title", FieldType::Str),
            make_field("version", FieldType::Str),
        ],
    )]);
    let canonical = canonicalize_or_panic(
        &[("2.6.0".to_string(), spec_a), ("2.7.2".to_string(), spec_b)],
        |_| "<test>".to_string(),
        &NonAdditiveOverrides::empty(),
    );
    assert_eq!(canonical.types.get("AboutDto").unwrap().fields.len(), 2);
}

#[test]
#[should_panic(expected = "FieldRemoved")]
fn canonicalize_or_panic_panics_on_non_additive_change() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![
            make_field("title", FieldType::Str),
            make_field("build_tag", FieldType::Str),
        ],
    )]);
    let spec_b = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    canonicalize_or_panic(
        &[("2.6.0".to_string(), spec_a), ("2.7.2".to_string(), spec_b)],
        |_| "<test>".to_string(),
        &NonAdditiveOverrides::empty(),
    );
}

#[test]
fn inline_enum_variant_addition_is_additive() {
    let spec_a = make_spec_with_types(vec![make_type(
        "ProcessorDto",
        vec![make_field(
            "state",
            FieldType::Opt(Box::new(FieldType::Enum(vec![
                "RUNNING".to_string(),
                "STOPPED".to_string(),
            ]))),
        )],
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![make_type(
        "ProcessorDto",
        vec![make_field(
            "state",
            FieldType::Opt(Box::new(FieldType::Enum(vec![
                "RUNNING".to_string(),
                "STOPPED".to_string(),
                "RUN_ONCE".to_string(),
            ]))),
        )],
    )]);
    let changes = check(&canonical, "2.8.0", &spec_b);
    assert!(
        changes.is_empty(),
        "inline enum growth should be additive, got: {changes:?}"
    );
}

#[test]
fn inline_enum_variant_removal_still_reports_field_type_changed() {
    let spec_a = make_spec_with_types(vec![make_type(
        "ProcessorDto",
        vec![make_field(
            "state",
            FieldType::Enum(vec!["RUNNING".to_string(), "STOPPED".to_string()]),
        )],
    )]);
    let canonical = canonicalize(&[("2.6.0".to_string(), spec_a)]);

    let spec_b = make_spec_with_types(vec![make_type(
        "ProcessorDto",
        vec![make_field(
            "state",
            FieldType::Enum(vec!["RUNNING".to_string()]),
        )],
    )]);
    let changes = check(&canonical, "2.7.2", &spec_b);
    assert_eq!(changes.len(), 1);
    assert!(matches!(
        changes[0],
        NonAdditiveChange::FieldTypeChanged { .. }
    ));
}

#[test]
fn real_spec_chain_passes_non_additive_detector() {
    let specs_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("specs");
    let all_parsed: Vec<(String, ApiSpec)> = discover_spec_versions(&specs_dir)
        .into_iter()
        .map(|v| {
            let p = specs_dir.join(&v).join("nifi-api.json");
            (v, load(p.to_str().unwrap()))
        })
        .collect();

    // This MUST pass. If it starts failing, a real non-additive change
    // landed in one of the shipped specs and needs a human decision.
    let canonical = canonicalize_or_panic(
        &all_parsed,
        |v| format!("crates/nifi-openapi-gen/specs/{v}/nifi-api.json"),
        &NonAdditiveOverrides::approved(),
    );

    // At least as many endpoints as 2.13.0, the largest spec so far.
    assert!(canonical.endpoints.len() >= 380);
}

#[test]
fn canonicalize_or_panic_respects_overrides() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![
            make_field("title", FieldType::Str),
            make_field("build_tag", FieldType::Str),
        ],
    )]);
    let spec_b = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    let mut overrides = NonAdditiveOverrides::empty();
    overrides.allow(NonAdditiveOverride::FieldRemoved {
        type_name: "AboutDto".to_string(),
        field: "build_tag".to_string(),
        reason: "deprecated, dropped server-side in 2.7".to_string(),
        replaced_by: None,
    });
    let canonical = canonicalize_or_panic(
        &[("2.6.0".to_string(), spec_a), ("2.7.2".to_string(), spec_b)],
        |_| "<test>".to_string(),
        &overrides,
    );
    // build_tag is still in canonical (it got merged in 2.6.0); the override
    // silences the detector but does not rewrite history.
    assert!(
        canonical
            .types
            .get("AboutDto")
            .unwrap()
            .fields
            .contains_key("build_tag")
    );
}

#[test]
fn canonicalize_or_panic_populates_per_version_specs() {
    let spec_a = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![make_field("title", FieldType::Str)],
    )]);
    let spec_b = make_spec_with_types(vec![make_type(
        "AboutDto",
        vec![
            make_field("title", FieldType::Str),
            make_field("version", FieldType::Str),
        ],
    )]);

    let canonical = canonicalize_or_panic(
        &[("2.6.0".to_string(), spec_a), ("2.7.2".to_string(), spec_b)],
        |v| format!("specs/{v}/nifi-api.json"),
        &NonAdditiveOverrides::empty(),
    );

    let field_counts: Vec<(&str, usize)> = canonical
        .specs_oldest_first()
        .into_iter()
        .map(|(version, spec)| (version, spec.all_types[0].fields.len()))
        .collect();
    assert_eq!(field_counts, [("2.6.0", 1), ("2.7.2", 2)]);
}

fn about_endpoint() -> Endpoint {
    let mut ep = make_endpoint(HttpMethod::Post, "/flow/about", "getAboutInfo");
    ep.body_kind = Some(RequestBodyKind::Json);
    ep.request_type = Some("AboutEntity".to_string());
    ep.response_kind = ResponseBodyKind::Json {
        schema_ref: "AboutEntity".to_string(),
    };
    ep.response_type = Some("AboutEntity".to_string());
    ep.query_params = vec![QueryParam {
        name: "verbose".to_string(),
        rust_name: "verbose".to_string(),
        required: false,
        ty: QueryParamType::Bool,
        enum_type_name: None,
        doc: None,
    }];
    ep
}

/// Check one changed endpoint against 2.6.0 and return the only reported change.
fn single_endpoint_change(edit: impl FnOnce(&mut ApiSpec)) -> NonAdditiveChange {
    let old = make_spec_with_endpoints(vec![about_endpoint()]);
    let mut new = old.clone();
    edit(&mut new);
    let canonical = canonicalize(&[("2.6.0".to_string(), old)]);
    let mut changes = check(&canonical, "2.7.2", &new);
    assert_eq!(changes.len(), 1, "got {changes:?}");
    changes.remove(0)
}

#[test]
fn reports_changes_to_an_endpoint_signature() {
    let removed = single_endpoint_change(|s| s.tags[0].endpoints[0].query_params.clear());
    assert_eq!(removed.rule_name(), "QueryParamRemoved");

    let request = single_endpoint_change(|s| {
        s.tags[0].endpoints[0].request_type = Some("OtherEntity".to_string());
    });
    assert_eq!(request.rule_name(), "RequestTypeChanged");

    let response = single_endpoint_change(|s| {
        s.tags[0].endpoints[0].response_type = Some("OtherEntity".to_string());
    });
    assert_eq!(response.rule_name(), "ResponseTypeChanged");

    let moved = single_endpoint_change(|s| s.tags[0].tag = "Controller".to_string());
    assert_eq!(moved.rule_name(), "EndpointTagChanged");
}

#[test]
fn reports_a_dto_that_became_an_envelope() {
    let old = make_spec_with_types(vec![make_type("AboutEntity", vec![])]);
    let mut new = old.clone();
    new.all_types[0].kind = TypeKind::Entity {
        field: "about".to_string(),
        inner: "AboutDto".to_string(),
    };
    let canonical = canonicalize(&[("2.6.0".to_string(), old)]);
    let changes = check(&canonical, "2.7.2", &new);
    assert_eq!(changes.len(), 1, "got {changes:?}");
    assert_eq!(changes[0].rule_name(), "TypeKindChanged");
}

#[test]
fn override_hint_can_be_pasted_into_approved() {
    let change = single_endpoint_change(|s| s.tags[0].endpoints[0].query_params.clear());
    let msg = change.panic_message("specs/2.7.2/nifi-api.json");
    assert!(
        msg.contains("NonAdditiveOverrides::approved"),
        "got:\n{msg}"
    );

    let start = msg.find("NonAdditiveOverride::QueryParamRemoved").unwrap();
    let end = start + msg[start..].find('}').unwrap() + 1;
    let snippet: String = msg[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(
        snippet,
        "NonAdditiveOverride::QueryParamRemoved { method: HttpMethod::Post, \
         path: \"/flow/about\".to_string(), param: \"verbose\".to_string(), \
         reason: \"<why this is safe>\".to_string(), replaced_by: None, }"
    );
}

#[test]
fn an_override_only_matches_its_own_location() {
    let change = single_endpoint_change(|s| s.tags[0].endpoints[0].query_params.clear());
    let entry = |param: &str| NonAdditiveOverride::QueryParamRemoved {
        method: HttpMethod::Post,
        path: "/flow/about".to_string(),
        param: param.to_string(),
        reason: "unused".to_string(),
        replaced_by: None,
    };
    let mut overrides = NonAdditiveOverrides::empty();
    overrides.allow(entry("other"));
    assert!(!overrides.allows(&change));
    overrides.allow(entry("verbose"));
    assert!(overrides.allows(&change));
}

#[test]
fn allows_ignores_replacement() {
    let change = single_endpoint_change(|s| s.tags[0].endpoints[0].query_params.clear());
    let mut overrides = NonAdditiveOverrides::empty();
    overrides.allow(NonAdditiveOverride::QueryParamRemoved {
        method: HttpMethod::Post,
        path: "/flow/about".to_string(),
        param: "verbose".to_string(),
        reason: "renamed".to_string(),
        replaced_by: Some("detailed".to_string()),
    });
    assert!(overrides.allows(&change));
}

/// A changed parameter changes the signature of the method for all versions.
#[test]
fn reports_changed_and_new_required_params() {
    fn endpoint(spec: &mut ApiSpec) -> &mut Endpoint {
        &mut spec.tags[0].endpoints[0]
    }
    let param = |required: bool| QueryParam {
        name: "extra".to_string(),
        rust_name: "extra".to_string(),
        required,
        ty: QueryParamType::Str,
        enum_type_name: None,
        doc: None,
    };
    let header = |required: bool| HeaderParam {
        name: "Range".to_string(),
        rust_name: "range".to_string(),
        required,
        doc: None,
    };
    let changes = [
        single_endpoint_change(|s| endpoint(s).query_params[0].required = true),
        single_endpoint_change(|s| endpoint(s).query_params[0].ty = QueryParamType::I32),
        single_endpoint_change(|s| endpoint(s).query_params.push(param(true))),
        single_endpoint_change(|s| endpoint(s).header_params.push(header(false))),
    ];
    for change in changes {
        assert_eq!(change.rule_name(), "ParamChanged", "{change:?}");
    }

    // A new optional query param is the usual way in which NiFi extends an endpoint.
    let old = make_spec_with_endpoints(vec![about_endpoint()]);
    let mut new = old.clone();
    endpoint(&mut new).query_params.push(param(false));
    let canonical = canonicalize(&[("2.6.0".to_string(), old)]);
    assert_eq!(check(&canonical, "2.7.2", &new), []);
}

#[test]
fn query_param_enum_may_only_gain_values() {
    let with_values = |values: &[&str]| {
        let mut ep = about_endpoint();
        let values = values.iter().map(|v| v.to_string()).collect();
        ep.query_params[0].ty = QueryParamType::Enum(values);
        make_spec_with_endpoints(vec![ep])
    };
    let canonical = canonicalize(&[("2.6.0".to_string(), with_values(&["A", "B"]))]);
    assert_eq!(
        check(&canonical, "2.7.2", &with_values(&["A", "B", "C"])),
        []
    );
    let changes = check(&canonical, "2.7.2", &with_values(&["A"]));
    assert_eq!(changes.len(), 1, "{changes:?}");
}
