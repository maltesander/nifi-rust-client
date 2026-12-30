use crate::parser::{ApiSpec, Endpoint, MultipartFieldType, QueryParamType, RequestBodyKind};
use crate::util::version_to_feature;

/// `cfg` expression that is true on every version older than `version`.
pub(super) fn older_versions_cfg(all_specs: &[(String, ApiSpec)], version: &str) -> String {
    let features: Vec<String> = all_specs
        .iter()
        .map(|(v, _)| v)
        .skip_while(|v| *v != version)
        .map(|v| format!("feature = \"{}\"", version_to_feature(v)))
        .collect();
    match features.as_slice() {
        [only] => format!("not({only})"),
        many => format!("not(any({}))", many.join(", ")),
    }
}

/// Arguments for calling the generated method of `endpoint`, in signature order:
/// path, query, header and body. Optional arguments are `None`, required ones get
/// a placeholder. `target` is the `rust_name` of a query param and the expression
/// to pass for it.
pub(super) fn call_args(endpoint: &Endpoint, target: Option<(&str, &str)>) -> String {
    let mut args: Vec<String> = Vec::new();
    for param in &endpoint.path_params {
        args.push(format!("\"{}\"", default_path_param_value(&param.name)));
    }
    for param in &endpoint.query_params {
        args.push(match target {
            Some((name, value)) if name == param.rust_name => value.to_string(),
            _ if param.required => default_required_query_param_value(&param.ty),
            _ => "None".to_string(),
        });
    }
    for param in &endpoint.header_params {
        args.push(if param.required { "\"test\"" } else { "None" }.to_string());
    }
    match &endpoint.body_kind {
        Some(RequestBodyKind::Json) => args.push("&Default::default()".to_string()),
        Some(RequestBodyKind::OctetStream) => args.push("vec![]".to_string()),
        Some(RequestBodyKind::Multipart) => {
            for field in &endpoint.multipart_fields {
                args.push(match (field.required, field.ty) {
                    (false, _) => "None".to_string(),
                    (true, MultipartFieldType::String) => "\"test\"".to_string(),
                    (true, MultipartFieldType::Bool) => "false".to_string(),
                    (true, MultipartFieldType::F64) => "0.0".to_string(),
                });
            }
            args.push("\"test.xml\"".to_string());
            args.push("vec![]".to_string());
        }
        Some(RequestBodyKind::Wildcard | RequestBodyKind::FormEncoded) | None => {}
    }
    args.join(",\n        ")
}

/// Return a sensible placeholder value for a path parameter.
pub(super) fn default_path_param_value(param_name: &str) -> String {
    match param_name {
        "producer" => "prometheus".to_string(),
        "id" | "process_group_id" | "parent_group_id" => "root".to_string(),
        other => format!("test-{other}"),
    }
}

/// Return a default value expression for a required query parameter.
pub(super) fn default_required_query_param_value(ty: &QueryParamType) -> String {
    match ty {
        QueryParamType::Bool => "false".to_string(),
        QueryParamType::I32 | QueryParamType::I64 => "0".to_string(),
        QueryParamType::F64 => "0.0".to_string(),
        QueryParamType::Str => "\"\"".to_string(),
        QueryParamType::Enum(_) => "None".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_type::ResponseBodyKind;
    use crate::parser::{HeaderParam, HttpMethod, PathParam, QueryParam};

    #[test]
    fn default_path_param_value_known_params() {
        assert_eq!(default_path_param_value("producer"), "prometheus");
        assert_eq!(default_path_param_value("id"), "root");
        assert_eq!(default_path_param_value("process_group_id"), "root");
        assert_eq!(default_path_param_value("parent_group_id"), "root");
        assert_eq!(default_path_param_value("uuid"), "test-uuid");
    }

    #[test]
    fn default_required_query_param_value_all_types() {
        assert_eq!(
            default_required_query_param_value(&QueryParamType::Bool),
            "false"
        );
        assert_eq!(
            default_required_query_param_value(&QueryParamType::I32),
            "0"
        );
        assert_eq!(
            default_required_query_param_value(&QueryParamType::I64),
            "0"
        );
        assert_eq!(
            default_required_query_param_value(&QueryParamType::F64),
            "0.0"
        );
        assert_eq!(
            default_required_query_param_value(&QueryParamType::Str),
            "\"\""
        );
        assert_eq!(
            default_required_query_param_value(&QueryParamType::Enum(vec![])),
            "None"
        );
    }

    #[test]
    fn older_versions_cfg_excludes_the_version_and_all_later_ones() {
        let empty = || ApiSpec {
            tags: vec![],
            all_types: vec![],
        };
        let specs = ["2.8.0", "2.9.0", "2.10.0"].map(|v| (v.to_string(), empty()));
        assert_eq!(
            older_versions_cfg(&specs, "2.10.0"),
            "not(feature = \"nifi-2-10-0\")"
        );
        assert_eq!(
            older_versions_cfg(&specs, "2.9.0"),
            "not(any(feature = \"nifi-2-9-0\", feature = \"nifi-2-10-0\"))"
        );
    }

    #[test]
    fn call_args_follow_the_method_signature() {
        let query = |name: &str, required: bool| QueryParam {
            name: name.to_string(),
            rust_name: name.to_string(),
            ty: QueryParamType::Bool,
            required,
            doc: None,
            enum_type_name: None,
        };
        let endpoint = Endpoint {
            method: HttpMethod::Post,
            path: "/foo/{id}".to_string(),
            fn_name: "post_foo".to_string(),
            raw_operation_id: "postFoo".to_string(),
            doc: None,
            description: None,
            path_params: vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            request_type: Some("FooEntity".to_string()),
            body_kind: Some(RequestBodyKind::Json),
            body_doc: None,
            multipart_fields: vec![],
            response_type: None,
            response_inner: None,
            response_field: None,
            response_kind: ResponseBodyKind::Empty,
            query_params: vec![query("a", true), query("b", false), query("c", false)],
            header_params: vec![HeaderParam {
                name: "Range".to_string(),
                rust_name: "range".to_string(),
                required: false,
                doc: None,
            }],
            success_responses: vec![],
            error_responses: vec![],
            security: None,
        };
        let args = call_args(&endpoint, Some(("b", "Some(true)")));
        let args: Vec<&str> = args.split(',').map(str::trim).collect();
        assert_eq!(
            args,
            [
                "\"root\"",
                "false",
                "Some(true)",
                "None",
                "None",
                "&Default::default()"
            ]
        );
    }
}
