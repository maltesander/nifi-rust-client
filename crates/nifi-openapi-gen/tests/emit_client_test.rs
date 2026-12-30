//! The emitters of the client and the CLI, which cover all NiFi versions, run on
//! small specs in which API is added, removed, renamed and brought back.

use std::collections::BTreeMap;
use std::path::Path;

use nifi_openapi_gen::build_api::{GenerateConfig, generate_cli};
use nifi_openapi_gen::canonical::{CanonicalSpec, canonicalize};
use nifi_openapi_gen::emit::client::emit_client;
use nifi_openapi_gen::non_additive_overrides::{NonAdditiveOverride, NonAdditiveOverrides};
use nifi_openapi_gen::spec_set::load_specs;
use nifi_openapi_gen::{HttpMethod, specs_dir};
use serde_json::{Value, json};

/// A spec with the given operations and schemas.
#[derive(Default, Clone)]
struct Spec {
    paths: serde_json::Map<String, Value>,
    schemas: serde_json::Map<String, Value>,
}

impl Spec {
    /// Add an operation named `id`. `extra` is merged into it.
    fn op(mut self, verb: &str, path: &str, id: &str, extra: Value) -> Self {
        let tag = if path.starts_with("/connectors") {
            "Connectors"
        } else {
            "Flow"
        };
        let params: Vec<Value> = path
            .split('/')
            .filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'))
            .map(|name| {
                json!({ "in": "path", "name": name, "required": true,
                        "schema": { "type": "string" } })
            })
            .chain(extra["query"].as_array().cloned().unwrap_or_default())
            .collect();
        let mut op = json!({
            "operationId": id,
            "summary": format!("Calls {id}."),
            "tags": [tag],
            "parameters": params,
            "responses": { "200": { "content": { "application/json": {
                "schema": { "$ref": "#/components/schemas/ThingDTO" } } } } }
        });
        if extra["body"].as_bool() == Some(true) {
            op["requestBody"] = json!({ "content": { "application/json": {
                "schema": { "$ref": "#/components/schemas/ThingDTO" } } } });
        }
        let entry = self.paths.entry(path).or_insert_with(|| json!({}));
        entry[verb] = op;
        self
    }

    fn schema(mut self, name: &str, properties: Value) -> Self {
        self.schemas.insert(
            name.to_string(),
            json!({ "type": "object", "properties": properties }),
        );
        self
    }
}

fn base() -> Spec {
    Spec::default()
        .schema("ThingDTO", json!({ "name": { "type": "string" } }))
        .op("get", "/flow/about", "getAbout", json!({}))
}

/// Write the specs to a new directory in the layout of `specs/`.
fn write_specs(specs: &[(&str, Spec)]) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "emit-client-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    for (version, spec) in specs {
        let doc = json!({ "openapi": "3.0.1", "paths": spec.paths,
                          "components": { "schemas": spec.schemas } });
        std::fs::create_dir_all(dir.join(version)).unwrap();
        std::fs::write(dir.join(version).join("nifi-api.json"), doc.to_string()).unwrap();
    }
    dir
}

fn canonical(specs: &[(&str, Spec)]) -> CanonicalSpec {
    let dir = write_specs(specs);
    let versions: Vec<String> = specs.iter().map(|(v, _)| v.to_string()).collect();
    let loaded = load_specs(&dir, &versions);
    std::fs::remove_dir_all(&dir).unwrap();
    canonicalize(&loaded)
}

fn emit_with(specs: &[(&str, Spec)], overrides: &NonAdditiveOverrides) -> BTreeMap<String, String> {
    emit_client(&canonical(specs), overrides)
        .into_iter()
        .map(|(path, content)| (path.display().to_string(), content))
        .collect()
}

fn emit(specs: &[(&str, Spec)]) -> BTreeMap<String, String> {
    emit_with(specs, &NonAdditiveOverrides::empty())
}

/// Source with all whitespace runs collapsed, so that line breaks do not matter.
fn flat(source: &str) -> String {
    source
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(", )", ")")
        .replace("( ", "(")
        .replace("[ ", "[")
        .replace(", }", " }")
        .replace(", ]", "]")
        .replace(" .", ".")
}

/// Attributes, docs, signature and body of a method.
fn method(source: &str, name: &str) -> String {
    let start = source
        .find(&format!("pub async fn {name}("))
        .unwrap_or_else(|| panic!("no method {name} in:\n{source}"));
    let before = source[..start].rfind("}\n").unwrap_or(0);
    let end = start + source[start..].find("\n    }\n").unwrap();
    flat(&source[before..end])
}

const SINCE_2_9: &str = "VersionRange { since: (2, 9), removed_in: None }";

#[test]
fn endpoint_in_every_version_has_no_check() {
    let files = emit(&[("2.6.0", base()), ("2.9.0", base())]);
    let about = method(&files["api/flow.rs"], "get_about");
    assert!(!about.contains("require_endpoint"), "{about}");
    assert!(!about.contains("cfg"), "{about}");
    assert!(!about.contains("Since"), "{about}");
}

#[test]
fn newer_endpoint_is_gated_and_checked() {
    let newer = base().op("get", "/flow/new/{id}", "getNew", json!({}));
    let files = emit(&[
        ("2.6.0", base()),
        ("2.9.0", newer.clone()),
        ("2.10.0", newer),
    ]);
    let new = method(&files["api/flow.rs"], "get_new");
    assert!(new.contains("#[cfg(feature = \"nifi-2-9-0\")]"), "{new}");
    assert!(new.contains("/// Since NiFi 2.9.0."), "{new}");
    assert!(
        new.contains(&format!(
            "self.client.require_endpoint(\"GET /flow/new/{{id}}\", &[crate::version::{SINCE_2_9}]).await?;"
        )),
        "{new}"
    );
}

fn renamed() -> [(&'static str, Spec); 2] {
    [
        ("2.6.0", base().op("get", "/flow/old", "getOld", json!({}))),
        ("2.9.0", base().op("get", "/flow/new", "getNew", json!({}))),
    ]
}

#[test]
fn removed_endpoint_stays_and_is_checked() {
    let files = emit(&renamed());
    let old = method(&files["api/flow.rs"], "get_old");
    assert!(old.contains("/// Removed in NiFi 2.9.0."), "{old}");
    assert!(!old.contains("cfg"), "{old}");
    assert!(
        old.contains("VersionRange { since: (2, 6), removed_in: Some((2, 9)) }"),
        "{old}"
    );
}

#[test]
fn renamed_endpoint_links_replacement() {
    let mut overrides = NonAdditiveOverrides::empty();
    overrides.allow(NonAdditiveOverride::EndpointRemoved {
        method: HttpMethod::Get,
        path: "/flow/old".to_string(),
        reason: "renamed".to_string(),
        replaced_by: Some("get_new".to_string()),
    });
    let files = emit_with(&renamed(), &overrides);
    let old = method(&files["api/flow.rs"], "get_old");
    assert!(
        old.contains("/// Removed in NiFi 2.9.0. Replaced by `get_new`."),
        "{old}"
    );
}

#[test]
fn endpoint_that_came_back_has_two_ranges() {
    let with = base().op("get", "/flow/x", "getX", json!({}));
    let files = emit(&[("2.6.0", with.clone()), ("2.9.0", base()), ("2.10.0", with)]);
    let x = method(&files["api/flow.rs"], "get_x");
    assert!(
        x.contains("/// Removed in NiFi 2.9.0. Again since 2.10.0."),
        "{x}"
    );
    assert_eq!(x.matches("VersionRange {").count(), 2, "{x}");
}

fn with_params(params: Value) -> Spec {
    base().op("get", "/flow/list", "getList", json!({ "query": params }))
}

fn string_param(name: &str) -> Value {
    json!({ "in": "query", "name": name, "schema": { "type": "string" } })
}

#[test]
fn removed_query_param_stays_in_signature() {
    let files = emit(&[
        (
            "2.6.0",
            with_params(json!([string_param("old"), string_param("keep")])),
        ),
        ("2.9.0", with_params(json!([string_param("keep")]))),
    ]);
    let list = method(&files["api/flow.rs"], "get_list");
    assert!(
        list.contains("(&self, keep: Option<&str>, old: Option<&str>)"),
        "{list}"
    );
    assert!(
        list.contains(
            "if let Some(v) = old { self.client.require_query_param(\"GET /flow/list\", \"old\""
        ),
        "{list}"
    );
    assert_eq!(list.matches("require_query_param").count(), 1, "{list}");
    assert!(!list.contains("require_endpoint"), "{list}");
}

fn newer_enum_param() -> [(&'static str, Spec); 2] {
    let level = json!({ "in": "query", "name": "level",
        "schema": { "type": "string", "enum": ["BASIC", "VERBOSE"] } });
    [
        ("2.6.0", with_params(json!([]))),
        ("2.9.0", with_params(json!([level]))),
    ]
}

#[test]
fn newer_query_param_is_not_gated() {
    let files = emit(&newer_enum_param());
    let list = method(&files["api/flow.rs"], "get_list");
    assert!(
        list.contains("level: Option<crate::types::Level>"),
        "{list}"
    );
    assert!(list.contains(SINCE_2_9), "{list}");
    assert!(!list.contains("cfg"), "{list}");
}

#[test]
fn enum_of_newer_param_on_old_endpoint_is_not_gated() {
    let files = emit(&newer_enum_param());
    let types = &files["types/flow.rs"];
    assert!(types.contains("pub enum Level"), "{types}");
    assert!(!types.contains("#[cfg"), "{types}");
}

/// `ThingDTO` with the given properties in addition to its name.
fn with_thing(extra: Value) -> Spec {
    let mut properties = json!({ "name": { "type": "string" } });
    for (key, value) in extra.as_object().unwrap() {
        properties[key] = value.clone();
    }
    base().schema("ThingDTO", properties)
}

#[test]
fn newer_field_is_gated() {
    let state = json!({ "runState": { "type": "string", "enum": ["RUNNING", "STOPPED"] } });
    let files = emit(&[("2.6.0", base()), ("2.9.0", with_thing(state))]);
    let types = &files["types/flow.rs"];
    let gate = "#[cfg(feature = \"nifi-2-9-0\")]";
    let field = types
        .find("pub run_state: Option<ThingDtoRunState>")
        .unwrap();
    let previous = types[..field].rfind("pub name:").unwrap();
    assert!(types[previous..field].contains(gate), "{types}");
    assert!(
        types[previous..field].contains("/// Since NiFi 2.9.0."),
        "{types}"
    );
    // The field, its enum and the five impls of the enum.
    assert_eq!(types.matches(gate).count(), 7, "{types}");
}

#[test]
fn removed_field_stays() {
    let files = emit(&[
        ("2.6.0", with_thing(json!({ "old": { "type": "string" } }))),
        ("2.9.0", base()),
    ]);
    let types = flat(&files["types/flow.rs"]);
    assert!(types.contains("/// Removed in NiFi 2.9.0."), "{types}");
    assert!(types.contains("pub old: Option<String>"), "{types}");
    assert!(!types.contains("cfg"), "{types}");
}

#[test]
fn newer_enum_variant_is_documented_but_not_gated() {
    let state = |values: Value| with_thing(json!({ "s": { "type": "string", "enum": values } }));
    let files = emit(&[
        ("2.6.0", state(json!(["RUNNING"]))),
        ("2.9.0", state(json!(["RUNNING", "STOPPED"]))),
    ]);
    let types = flat(&files["types/flow.rs"]);
    assert!(
        types.contains("Running, /// Since NiFi 2.9.0. Stopped,"),
        "{types}"
    );
    assert!(!types.contains("cfg"), "{types}");
}

#[test]
fn tag_with_only_newer_endpoints_is_gated() {
    let newer = base().op("get", "/connectors/{id}", "getConnector", json!({}));
    let files = emit(&[("2.6.0", base()), ("2.9.0", newer)]);
    let api = flat(&files["api/mod.rs"]);
    let gate = "#[cfg(feature = \"nifi-2-9-0\")]";
    assert!(
        api.contains(&format!("{gate} pub mod connectors;")),
        "{api}"
    );
    assert!(
        api.contains(&format!("{gate} pub fn connectors(&self)")),
        "{api}"
    );
    assert!(api.contains("pub mod flow;"), "{api}");
    assert_eq!(api.matches(gate).count(), 2, "{api}");
}

#[test]
fn list_and_map_enums_are_typed() {
    let values = json!({ "type": "string", "enum": ["LOCAL", "CLUSTER"] });
    let spec = with_thing(json!({
        "scopes": { "type": "array", "items": values },
        "byName": { "type": "object", "additionalProperties": values },
    }));
    let types = flat(&emit(&[("2.6.0", spec.clone()), ("2.9.0", spec)])["types/flow.rs"]);
    assert!(types.contains("Vec<ThingDtoScopes>"), "{types}");
    assert!(
        types.contains("HashMap<String, Option<ThingDtoByName>>"),
        "{types}"
    );
}

#[test]
fn delete_has_no_body() {
    let spec = base().op("delete", "/flow/x", "deleteX", json!({ "body": true }));
    let files = emit(&[("2.6.0", spec.clone()), ("2.9.0", spec)]);
    let delete = method(&files["api/flow.rs"], "delete_x");
    assert!(delete.contains("delete_x(&self)"), "{delete}");
}

#[test]
fn structs_can_be_built_with_default_outside_the_crate() {
    let types = &emit(&[("2.6.0", base()), ("2.9.0", base())])["types/flow.rs"];
    let start = types.find("pub struct ThingDto").unwrap();
    assert!(!types[..start].contains("non_exhaustive"), "{types}");
    assert!(types[..start].contains("Default"), "{types}");
}

/// The generated source of the CLI.
fn cli(specs: &[(&str, Spec)]) -> String {
    let dir = write_specs(specs);
    let config = GenerateConfig::from_specs_dir(&dir);
    generate_cli(&dir, &dir, &config);
    let source = std::fs::read_to_string(dir.join("generated_cli.rs")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    flat(&source)
}

/// Older servers still have it, and the client keeps the method.
#[test]
fn cli_keeps_a_removed_endpoint() {
    let old = base().op("get", "/flow/old", "getOld", json!({}));
    let source = cli(&[("2.6.0", old), ("2.9.0", base())]);
    assert!(
        source.contains(
            r#"/// Calls getOld. Removed in NiFi 2.9.0. #[command(name = "get-old")] GetOld("#
        ),
        "{source}"
    );
    assert!(source.contains("client.flow().get_old().await"), "{source}");
}

#[test]
fn cli_passes_a_removed_parameter() {
    let param =
        |name: &str| json!({ "in": "query", "name": name, "schema": { "type": "boolean" } });
    let spec = |params: Value| base().op("get", "/flow/x", "getX", json!({ "query": params }));
    let source = cli(&[
        ("2.6.0", spec(json!([param("uiOnly"), param("deep")]))),
        ("2.9.0", spec(json!([param("deep")]))),
    ]);
    assert!(
        source.contains("get_x(args.deep, args.ui_only)"),
        "{source}"
    );
}

/// The client takes an `Option` as soon as one version does.
#[test]
fn cli_parameter_that_became_required_stays_optional() {
    let spec = |required: bool| {
        let param = json!({ "in": "query", "name": "deep", "required": required,
                            "schema": { "type": "boolean" } });
        base().op("get", "/flow/x", "getX", json!({ "query": [param] }))
    };
    let source = cli(&[("2.6.0", spec(false)), ("2.9.0", spec(true))]);
    assert!(source.contains("pub deep: Option<bool>"), "{source}");
}

#[test]
fn cli_accepts_the_enum_values_of_all_versions() {
    let spec = |values: Value| {
        let param = json!({ "in": "query", "name": "mode",
                            "schema": { "type": "string", "enum": values } });
        base().op("get", "/flow/x", "getX", json!({ "query": [param] }))
    };
    let source = cli(&[
        ("2.6.0", spec(json!(["OLD", "BOTH"]))),
        ("2.9.0", spec(json!(["BOTH", "NEW"]))),
    ]);
    assert!(
        source.contains(r#"value_parser = ["BOTH", "NEW", "OLD"]"#),
        "{source}"
    );
}

/// Path parameters are camelCase in the path and snake_case in Rust.
#[test]
fn cli_dry_run_fills_in_every_path_parameter() {
    let source = cli(&[(
        "2.6.0",
        base().op("get", "/flow/{contextId}", "getX", json!({})),
    )]);
    assert!(
        source
            .contains(r#"replace("{contextId}", &crate::dry_run::encode_segment(&args.context_id"#),
        "{source}"
    );
}

fn real() -> BTreeMap<String, String> {
    let dir = specs_dir();
    let versions = nifi_openapi_gen::util::discover_spec_versions(&dir);
    emit_client(
        &canonicalize(&load_specs(&dir, &versions)),
        &NonAdditiveOverrides::approved(),
    )
    .into_iter()
    .map(|(path, content)| (path.display().to_string(), content))
    .collect()
}

#[test]
fn real_specs_check_only_newer_api() {
    let files = real();
    let api: String = files
        .iter()
        .filter(|(name, _)| name.starts_with("api/"))
        .map(|(_, content)| content.as_str())
        .collect();
    // Methods for binary downloads exist twice, buffered and as a stream.
    let extra_streams = api
        .split("pub async fn ")
        .filter(|m| m.split('(').next().unwrap().ends_with("_stream"))
        .filter(|m| m.contains("require_endpoint"))
        .count();
    assert_eq!(api.matches("require_endpoint").count(), 80 + extra_streams);
    let params: std::collections::BTreeSet<&str> =
        ["flowMetricsReportingStrategy", "includeComponentState"]
            .into_iter()
            .filter(|p| api.contains(&format!("\"{p}\",")))
            .collect();
    assert_eq!(params.len(), 2);
    assert_eq!(
        files["newest.rs"].trim(),
        "pub(crate) const NEWEST_KNOWN: (u64, u64) = (2, 13);"
    );
}

#[test]
fn output_is_deterministic() {
    assert_eq!(real(), real());
}

/// Structs derive `Default`, so the type of a required field needs one too.
#[test]
fn only_the_enum_of_a_required_field_has_a_default() {
    let mut spec = base().schema(
        "ThingDTO",
        json!({
            "kind": { "type": "string", "enum": ["A", "B"] },
            "state": { "type": "string", "enum": ["ON", "OFF"] }
        }),
    );
    spec.schemas["ThingDTO"]["required"] = json!(["kind"]);
    let files = emit(&[("2.6.0", spec.clone()), ("2.9.0", spec)]);
    let types: String = files
        .iter()
        .filter(|(path, _)| path.starts_with("types/"))
        .map(|(_, content)| content.as_str())
        .collect();
    assert!(types.contains("pub kind: ThingDtoKind,"), "{types}");
    assert!(types.contains("impl Default for ThingDtoKind"), "{types}");
    assert!(!types.contains("impl Default for ThingDtoState"), "{types}");
}

/// Only reachable after someone approved the change. The endpoint has to stay
/// usable on the servers that do not know the parameter.
#[test]
fn param_that_became_required_stays_optional() {
    let old = base().op("get", "/flow/list", "getList", json!({}));
    let query = json!([{ "in": "query", "name": "must", "required": true,
                         "schema": { "type": "string" } }]);
    let new = base().op("get", "/flow/list", "getList", json!({ "query": query }));
    let files = emit(&[("2.6.0", old), ("2.9.0", new)]);
    assert!(files["api/flow.rs"].contains("must: Option<&str>"));
}

#[test]
#[should_panic(expected = "NAMING_OVERRIDES")]
fn moved_endpoint_with_the_same_name_stops() {
    let old = base().op("get", "/flow/old", "getX", json!({}));
    let new = base().op("get", "/flow/new", "getX", json!({}));
    emit(&[("2.6.0", old), ("2.9.0", new)]);
}

#[test]
fn version_is_documented_without_a_summary() {
    let mut new = base().op("get", "/flow/new", "getNew", json!({}));
    new.paths["/flow/new"]["get"]["summary"] = Value::Null;
    let files = emit(&[("2.6.0", base()), ("2.9.0", new)]);
    assert!(files["api/flow.rs"].contains("Since NiFi 2.9.0."));
}

#[test]
fn path_params_are_matched_to_camel_case_and_hyphenated_placeholders() {
    let spec = base()
        .op("get", "/flow/latest/{componentId}", "getLatest", json!({}))
        .op("get", "/flow/drops/{drop-request-id}", "getDrop", json!({}));
    let files = emit(&[("2.6.0", spec)]);
    let api = &files["api/flow.rs"];
    for (name, param) in [
        ("get_latest", "component_id"),
        ("get_drop", "drop_request_id"),
    ] {
        let method = method(api, name);
        assert!(method.contains(&format!("{param}: &str")), "{method}");
        let encoded = format!("encode_path_segment({param})");
        assert!(method.contains(&encoded), "{method}");
    }
}

/// "2.10.0" sorts first as a string, so lexical order does not pass.
#[test]
fn docs_come_from_the_newest_version() {
    let spec = |doc: &str| {
        with_thing(json!({ "size": { "type": "string", "description": format!("Size {doc}.") } }))
    };
    let files = emit(&[
        ("2.6.0", spec("old")),
        ("2.9.0", spec("middle")),
        ("2.10.0", spec("new")),
    ]);
    let types = &files["types/flow.rs"];
    assert!(types.contains("/// Size new."), "{types}");
    assert!(!types.contains("Size middle"), "{types}");
    assert!(files["newest.rs"].contains("(2, 10)"));
}
