//! Emits the methods of the generated resource structs, for both static and
//! dynamic mode. The modes differ only in the DTO module, the way they reach
//! `NifiClient`, and the version checks that dynamic mode adds.

use std::collections::BTreeMap;

use crate::canonical::VersionSet;
use crate::emit::common::response_return_type;
use crate::parser::{
    Endpoint, HttpMethod, MultipartField, MultipartFieldType, PathParam, QueryParam, QueryParamType,
};
use crate::util::{camel_to_snake, escape_keyword};
use crate::version_ranges::VersionRanges;

/// Rust type for a multipart field in a generated method signature.
fn multipart_field_rust_type(ty: MultipartFieldType) -> &'static str {
    match ty {
        MultipartFieldType::String => "&str",
        MultipartFieldType::Bool => "bool",
        MultipartFieldType::F64 => "f64",
    }
}

/// Emit the `", name: type"` fragments for a Multipart endpoint's
/// non-file schema properties, preserving the alphabetic order set by
/// the parser. Includes the trailing `filename` / `data` pair.
fn multipart_body_signature(fields: &[MultipartField]) -> String {
    let mut s = String::new();
    for f in fields {
        let rust_ty = multipart_field_rust_type(f.ty);
        let name = escape_keyword(&f.rust_name);
        if f.required {
            s.push_str(&format!(", {name}: {rust_ty}"));
        } else {
            s.push_str(&format!(", {name}: Option<{rust_ty}>"));
        }
    }
    s.push_str(", filename: &str, data: Vec<u8>");
    s
}

/// Emit the `let mut fields: Vec<(&str, String)> ...` preamble that
/// collects multipart form fields prior to the dispatch call. Returns
/// an empty string when `fields` is empty.
fn multipart_fields_preamble(fields: &[MultipartField], indent: &str) -> String {
    if fields.is_empty() {
        return String::new();
    }
    let mut s = String::new();
    s.push_str(&format!(
        "{indent}let mut fields: Vec<(&str, String)> = Vec::new();\n"
    ));
    for f in fields {
        let rust_name = escape_keyword(&f.rust_name);
        let wire = &f.name;
        if f.required {
            s.push_str(&format!(
                "{indent}fields.push((\"{wire}\", {rust_name}.to_string()));\n"
            ));
        } else {
            s.push_str(&format!(
                "{indent}if let Some(v) = {rust_name} {{ fields.push((\"{wire}\", v.to_string())); }}\n"
            ));
        }
    }
    s
}

/// What dynamic mode needs to emit the version checks of an endpoint.
pub struct DynamicMethodCtx<'a> {
    /// Versions that have the endpoint.
    pub endpoint_versions: &'a VersionSet,
    /// Versions that have each query param, by wire name.
    pub query_param_versions: &'a BTreeMap<String, VersionSet>,
    /// Name of the variant in the generated `Endpoint` enum.
    pub endpoint_variant: String,
}

/// What the unified client needs to emit the version checks of an endpoint.
pub struct ClientMethodCtx<'a> {
    /// `"METHOD /path"`, for error messages.
    pub endpoint: String,
    /// `#[cfg]` line of the method, or an empty string.
    pub gate: String,
    /// Versions that have the endpoint. `None` if all supported ones do.
    pub ranges: Option<&'a VersionRanges>,
    /// Versions of the query params that not every version of the endpoint has.
    pub query_param_ranges: &'a BTreeMap<String, VersionRanges>,
}

/// Which client the emitted method belongs to.
pub enum EmitMode<'a> {
    /// The client of one NiFi version. `emit_api_with_prefix` rewrites
    /// `crate::types` to the types of that version afterwards.
    Static,
    /// `DynamicClient`, which covers all versions.
    Dynamic(DynamicMethodCtx<'a>),
    /// The one client for all versions.
    #[doc(hidden)]
    Client(ClientMethodCtx<'a>),
}

impl EmitMode<'_> {
    /// Module path of the DTOs the emitted code refers to.
    fn types_path(&self) -> &'static str {
        match self {
            EmitMode::Static | EmitMode::Client(_) => "crate::types",
            EmitMode::Dynamic(_) => "crate::dynamic::types",
        }
    }
}

/// Whether this endpoint should also be emitted in a streaming variant.
/// True iff the response body is a raw byte payload.
pub fn endpoint_has_stream_variant(ep: &Endpoint) -> bool {
    use crate::content_type::ResponseBodyKind;
    matches!(
        ep.response_kind,
        ResponseBodyKind::OctetStream | ResponseBodyKind::Wildcard
    )
}

/// Emit the body of a method for the given endpoint into `out`.
///
/// The caller is responsible for emitting the enclosing `impl`
/// block and the struct declaration; this function only appends
/// the method itself (doc comment + signature + body).
pub fn emit_method(ep: &Endpoint, mode: &EmitMode<'_>, out: &mut String) {
    emit_method_variant(ep, mode, false, out);
    if endpoint_has_stream_variant(ep) {
        emit_method_variant(ep, mode, true, out);
    }
}

fn emit_method_variant(ep: &Endpoint, mode: &EmitMode<'_>, stream: bool, out: &mut String) {
    // Form-encoded endpoints are written by hand, for example NifiClient::login.
    if ep.body_kind == Some(crate::parser::RequestBodyKind::FormEncoded) {
        return;
    }

    if let EmitMode::Client(ctx) = mode {
        out.push_str(&ctx.gate);
    }
    if let Some(doc) = &ep.doc {
        if stream {
            out.push_str("    /// Streaming variant: yields body chunks as they arrive instead of buffering the whole response.\n    ///\n");
        }
        out.push_str(&format!("    /// {}\n", doc_line(doc)));
        if let Some(desc) = &ep.description {
            out.push_str("    ///\n");
            for line in desc.lines() {
                out.push_str(&format!("    /// {line}\n"));
            }
        }
        out.push_str(&format!(
            "    ///\n    /// Calls `{} /nifi-api{}`.\n",
            ep.method.as_str(),
            ep.path
        ));
        emit_param_docs(out, ep);
        emit_error_and_permission_docs(out, ep);
    }

    let return_ty = response_return_type(ep, mode.types_path(), stream);

    let path_param_args: String = ep
        .path_params
        .iter()
        .map(|p| format!(", {}: &str", escape_keyword(&p.name)))
        .collect();

    use crate::parser::RequestBodyKind;
    // No DELETE helper sends a body. Dynamic mode still takes the argument
    // because removing it would change published method signatures.
    let body_arg = match (&ep.body_kind, mode) {
        (_, EmitMode::Static | EmitMode::Client(_)) if ep.method == HttpMethod::Delete => {
            String::new()
        }
        (Some(RequestBodyKind::Json), _) => match &ep.request_type {
            Some(ty) => format!(", body: &{}::{ty}", mode.types_path()),
            None => ", body: &serde_json::Value".to_string(),
        },
        (Some(RequestBodyKind::OctetStream), _) => ", data: Vec<u8>".to_string(),
        (Some(RequestBodyKind::Multipart), _) => multipart_body_signature(&ep.multipart_fields),
        (Some(RequestBodyKind::Wildcard | RequestBodyKind::FormEncoded) | None, _) => String::new(),
    };

    let query_param_args: String = ep
        .query_params
        .iter()
        .map(|qp| {
            let rust_type = query_param_rust_type(qp, mode.types_path());
            if qp.required {
                format!(", {}: {rust_type}", escape_keyword(&qp.rust_name))
            } else {
                format!(", {}: Option<{rust_type}>", escape_keyword(&qp.rust_name))
            }
        })
        .collect();

    let header_param_args: String = ep
        .header_params
        .iter()
        .map(|hp| {
            let name = escape_keyword(&hp.rust_name);
            if hp.required {
                format!(", {name}: &str")
            } else {
                format!(", {name}: Option<&str>")
            }
        })
        .collect();

    let fn_name = &ep.fn_name;
    let suffix = if stream { "_stream" } else { "" };
    out.push_str(&format!(
        "    pub async fn {fn_name}{suffix}(&self{path_param_args}{query_param_args}{header_param_args}{body_arg}) -> Result<{return_ty}, NifiError> {{\n",
    ));
    emit_method_body(out, ep, mode, stream);
    out.push_str("    }\n\n");
}

/// Joins `text` into one line. A line break would end the `///` comment and turn
/// the rest of the text into code.
fn doc_line(text: &str) -> String {
    text.split(['\n', '\r'])
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Appends a `# Parameters` rustdoc section for the path params, query params and
/// body that have a description.
fn emit_param_docs(out: &mut String, ep: &Endpoint) {
    let path_docs: Vec<(&str, &str)> = ep
        .path_params
        .iter()
        .filter_map(|p| p.doc.as_deref().map(|d| (p.name.as_str(), d)))
        .collect();
    let query_docs: Vec<(&str, &str)> = ep
        .query_params
        .iter()
        .filter_map(|p| p.doc.as_deref().map(|d| (p.rust_name.as_str(), d)))
        .collect();
    let has_body_doc = ep.body_doc.is_some() && ep.request_type.is_some();

    if path_docs.is_empty() && query_docs.is_empty() && !has_body_doc {
        return;
    }

    out.push_str("    ///\n    /// # Parameters\n");
    for (name, doc) in &path_docs {
        out.push_str(&format!("    /// - `{name}`: {}\n", doc_line(doc)));
    }
    for (name, doc) in &query_docs {
        out.push_str(&format!("    /// - `{name}`: {}\n", doc_line(doc)));
    }
    if let Some(doc) = &ep.body_doc
        && ep.request_type.is_some()
    {
        out.push_str(&format!("    /// - `body`: {}\n", doc_line(doc)));
    }
}

/// Appends `# Returns`, `# Errors`, and `# Permissions` rustdoc sections.
fn emit_error_and_permission_docs(out: &mut String, ep: &Endpoint) {
    if !ep.success_responses.is_empty() {
        out.push_str("    ///\n    /// # Returns\n");
        for (code, desc) in &ep.success_responses {
            out.push_str(&format!("    /// - `{code}`: {}\n", doc_line(desc)));
        }
    }

    if !ep.error_responses.is_empty() {
        out.push_str("    ///\n    /// # Errors\n");
        for (code, desc) in &ep.error_responses {
            out.push_str(&format!("    /// - `{code}`: {}\n", doc_line(desc)));
        }
    }

    if let Some(policies) = &ep.security {
        out.push_str("    ///\n    /// # Permissions\n");
        match policies.len() {
            0 => out.push_str("    /// No authentication required.\n"),
            1 => out.push_str(&format!("    /// Requires `{}`.\n", doc_line(&policies[0]))),
            _ => {
                for p in policies {
                    out.push_str(&format!("    /// - `{}`\n", doc_line(p)));
                }
            }
        }
    }
}

/// Expression for the request path. Every param value is percent-encoded, so that
/// a `/` or `?` in it cannot change the URL.
fn path_expr(ep: &Endpoint) -> String {
    let mut template = String::new();
    let mut args = String::new();
    let mut rest = ep.path.as_str();
    while let Some((before, after)) = rest.split_once('{') {
        let (placeholder, after) = after
            .split_once('}')
            .unwrap_or_else(|| panic!("unclosed placeholder in path {}", ep.path));
        // `PathParam::name` is snake_case, the spec's placeholder is not.
        let name = camel_to_snake(placeholder);
        let param = ep
            .path_params
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("path {} has no parameter for {{{placeholder}}}", ep.path));
        template.push_str(before);
        template.push_str("{}");
        args.push_str(&format!(
            ", crate::url::{}({})",
            path_encode_fn(param),
            escape_keyword(&param.name)
        ));
        rest = after;
    }
    template.push_str(rest);
    if args.is_empty() {
        format!("\"{template}\"")
    } else {
        format!("&format!(\"{template}\"{args})")
    }
}

fn query_param_rust_type(qp: &QueryParam, types_path: &str) -> String {
    match &qp.ty {
        QueryParamType::Str => "&str".to_string(),
        QueryParamType::Bool => "bool".to_string(),
        QueryParamType::I32 => "i32".to_string(),
        QueryParamType::I64 => "i64".to_string(),
        QueryParamType::F64 => "f64".to_string(),
        QueryParamType::Enum(_) => {
            let type_name = qp
                .enum_type_name
                .as_deref()
                .expect("enum param must have type name");
            format!("{types_path}::{type_name}")
        }
    }
}

/// Returns (prelude_lines, header_arg_expr) for emitting extra_headers.
///
/// - If no header params: prelude is empty, header_arg_expr is `"&[]"`.
/// - If all required: prelude is empty, header_arg_expr is an array literal.
/// - If any optional: prelude builds a `Vec`, header_arg_expr is `"__headers.as_slice()"`.
///
/// `indent` is the string prepended to every emitted line (e.g. `"        "` for 8 spaces).
fn emit_headers_setup(ep: &Endpoint, indent: &str) -> (String, String) {
    if ep.header_params.is_empty() {
        return (String::new(), "&[]".to_string());
    }
    if ep.header_params.iter().all(|h| h.required) {
        let pairs: Vec<String> = ep
            .header_params
            .iter()
            .map(|h| format!("(\"{}\", {})", h.name, escape_keyword(&h.rust_name)))
            .collect();
        return (String::new(), format!("&[{}]", pairs.join(", ")));
    }
    // At least one optional: build a Vec.
    let mut prelude = String::new();
    prelude.push_str(&format!(
        "{indent}let mut __headers: Vec<(&str, &str)> = Vec::new();\n"
    ));
    for hp in &ep.header_params {
        let rust_name = escape_keyword(&hp.rust_name);
        if hp.required {
            prelude.push_str(&format!(
                "{indent}__headers.push((\"{}\", {}));\n",
                hp.name, rust_name
            ));
        } else {
            prelude.push_str(&format!(
                "{indent}if let Some(v) = {} {{\n{indent}    __headers.push((\"{}\", v));\n{indent}}}\n",
                rust_name, hp.name
            ));
        }
    }
    (prelude, "__headers.as_slice()".to_string())
}

/// Name of the `crate::url` helper used to substitute a path param.
/// Multi-segment params (slash-permitting OpenAPI `pattern`) preserve
/// their `/` separators; everything else encodes them.
fn path_encode_fn(pp: &PathParam) -> &'static str {
    if pp.multi_segment {
        "encode_path_multi_segment"
    } else {
        "encode_path_segment"
    }
}

/// Emit the statements of the method. They must not log the request, because
/// `NifiClient::build_request` already does.
fn emit_method_body(out: &mut String, ep: &Endpoint, mode: &EmitMode<'_>, stream: bool) {
    if let EmitMode::Dynamic(ctx) = mode {
        out.push_str(&format!(
            "        self.client.require_endpoint(Endpoint::{}).await?;\n",
            ctx.endpoint_variant,
        ));
    }
    if let EmitMode::Client(ctx) = mode
        && let Some(ranges) = ctx.ranges
    {
        out.push_str(&format!(
            "        self.client.require_endpoint(\"{}\", {}).await?;\n",
            ctx.endpoint,
            ranges_expr(ranges),
        ));
    }

    if !ep.query_params.is_empty() {
        out.push_str("        let mut query: Vec<(&str, String)> = vec![];\n");
        for qp in &ep.query_params {
            let rust_name = escape_keyword(&qp.rust_name);
            let name = &qp.name;
            let guard = query_param_guard(qp, mode);
            if qp.required {
                out.push_str(&format!(
                    "{guard}        query.push((\"{name}\", {rust_name}.to_string()));\n"
                ));
            } else {
                out.push_str(&format!(
                    "        if let Some(v) = {rust_name} {{ {guard} query.push((\"{name}\", v.to_string())); }}\n"
                ));
            }
        }
    }

    let (headers_prelude, header_arg) = emit_headers_setup(ep, "        ");
    out.push_str(&headers_prelude);
    out.push_str(&multipart_fields_preamble(&ep.multipart_fields, "        "));
    emit_call(out, ep, mode, &header_arg, stream);
}

/// Statements that return `UnsupportedQueryParam` if the detected version does not
/// have the param. Empty if every version of the endpoint has it.
fn query_param_guard(qp: &QueryParam, mode: &EmitMode<'_>) -> String {
    let ctx = match mode {
        EmitMode::Static => return String::new(),
        EmitMode::Client(ctx) => {
            return ctx
                .query_param_ranges
                .get(&qp.name)
                .map_or(String::new(), |ranges| {
                    format!(
                        "self.client.require_query_param(\"{}\", \"{}\", {}).await?;\n",
                        ctx.endpoint,
                        qp.name,
                        ranges_expr(ranges),
                    )
                });
        }
        EmitMode::Dynamic(ctx) => ctx,
    };
    let Some(versions) = ctx
        .query_param_versions
        .get(&qp.name)
        .filter(|versions| *versions != ctx.endpoint_versions)
    else {
        return String::new();
    };
    let variant = &ctx.endpoint_variant;
    let param = &qp.name;
    let supported: Vec<String> = versions
        .iter()
        .map(|v| format!("\"{v}\".to_string()"))
        .collect();
    format!(
        "let __detected = self.client.detected_version_str();
         if !crate::dynamic::availability::query_param_supported(Endpoint::{variant}, \"{param}\", &__detected) {{
             return Err(NifiError::UnsupportedQueryParam {{
                 endpoint: Endpoint::{variant}.as_str(),
                 param: \"{param}\",
                 detected_version: __detected,
                 supported_in: vec![{}],
             }});
         }}\n",
        supported.join(", "),
    )
}

/// The ranges as an expression of type `&[VersionRange]`.
fn ranges_expr(ranges: &VersionRanges) -> String {
    use crate::emit::client::major_minor;
    let ranges: Vec<String> = ranges
        .0
        .iter()
        .map(|range| {
            let removed_in = match &range.removed_in {
                Some(version) => format!("Some({})", major_minor(version)),
                None => "None".to_string(),
            };
            format!(
                "crate::version::VersionRange {{ since: {}, removed_in: {removed_in} }}",
                major_minor(&range.since)
            )
        })
        .collect();
    format!("&[{}]", ranges.join(", "))
}

// ──────────────────────────── HTTP helper call ────────────────────────────

/// The `NifiClient` helper an endpoint is sent through.
struct HelperCall {
    name: &'static str,
    /// Arguments between the headers and the query, including the leading `, `.
    body_args: &'static str,
}

/// Pick the `NifiClient` helper for an endpoint. Both modes use this table, so
/// they always send the same HTTP method, body and query.
///
/// Panics when no helper fits. Falling back to a similar helper would silently
/// drop the query or the body.
fn select_helper(ep: &Endpoint, stream: bool) -> HelperCall {
    use crate::content_type::{RequestBodyKind as Body, ResponseBodyKind as Response};

    const NO_BODY: &str = "";
    const JSON: &str = ", body";
    const BYTES: &str = ", data.into()";
    const FILE: &str = ", filename, data.into()";
    const FORM: &str = ", &fields, filename, data.into()";

    let unsupported = || -> ! {
        panic!(
            "no HTTP helper for {} {} (body: {:?}, response: {:?}, query params: {}). \
             Add one to crates/nifi-rust-client/src/client.rs and select it in \
             emit/method.rs::select_helper.",
            ep.method.as_str(),
            ep.path,
            ep.body_kind,
            ep.response_kind,
            !ep.query_params.is_empty(),
        )
    };

    // `*/*` request bodies carry no usable schema and are sent without a body.
    let body = match &ep.body_kind {
        Some(Body::Wildcard) | None => None,
        Some(Body::FormEncoded) => unsupported(),
        Some(kind @ (Body::Json | Body::OctetStream | Body::Multipart)) => Some(kind),
    };
    let has_query = !ep.query_params.is_empty();
    let has_fields = !ep.multipart_fields.is_empty();

    let (name, body_args) = match (&ep.method, &ep.response_kind) {
        (HttpMethod::Get, response) => {
            if body.is_some() {
                unsupported()
            }
            let name = match (response, has_query) {
                (Response::Json { .. }, false) => "get",
                (Response::Json { .. }, true) => "get_with_query",
                (Response::Text | Response::Xml, false) => "get_text",
                (Response::Text | Response::Xml, true) => unsupported(),
                (Response::OctetStream | Response::Wildcard, false) if stream => "get_bytes_stream",
                (Response::OctetStream | Response::Wildcard, true) if stream => {
                    "get_bytes_stream_with_query"
                }
                (Response::OctetStream | Response::Wildcard, false) => "get_bytes",
                (Response::OctetStream | Response::Wildcard, true) => "get_bytes_with_query",
                (Response::Empty, false) => "get_void",
                (Response::Empty, true) => "get_void_with_query",
            };
            (name, NO_BODY)
        }
        // NiFi declares a body on some DELETE endpoints but does not read it.
        (HttpMethod::Delete, response) => {
            let name = match (response, has_query) {
                (Response::Json { .. }, false) => "delete_returning",
                (Response::Json { .. }, true) => "delete_returning_with_query",
                (Response::Empty, false) => "delete",
                (Response::Empty, true) => "delete_with_query",
                (
                    Response::Text | Response::Xml | Response::OctetStream | Response::Wildcard,
                    _,
                ) => unsupported(),
            };
            (name, NO_BODY)
        }
        (HttpMethod::Post, Response::Json { .. }) => match (body, has_query) {
            (Some(Body::Json), false) => ("post", JSON),
            (Some(Body::Json), true) => ("post_with_query", JSON),
            (Some(Body::OctetStream), false) => ("post_octet_stream", BYTES),
            (Some(Body::Multipart), false) if has_fields => ("post_multipart_with_fields", FORM),
            (Some(Body::Multipart), false) => ("post_multipart", FILE),
            (None, false) => ("post_no_body", NO_BODY),
            (_, _) => unsupported(),
        },
        (HttpMethod::Post, Response::Text | Response::Xml) => match (body, has_query) {
            (Some(Body::Json), false) => ("post_returning_text", JSON),
            (Some(Body::OctetStream), false) => ("post_octet_stream_returning_text", BYTES),
            (_, _) => unsupported(),
        },
        (HttpMethod::Post, Response::Empty) => match (body, has_query) {
            (Some(Body::Json), false) => ("post_void", JSON),
            (Some(Body::Json), true) => ("post_void_with_query", JSON),
            (Some(Body::OctetStream), false) => ("post_void_octet_stream", BYTES),
            (Some(Body::Multipart), false) if !has_fields => ("post_void_multipart", FILE),
            (None, false) => ("post_void_no_body", NO_BODY),
            (_, _) => unsupported(),
        },
        (HttpMethod::Put, Response::Json { .. }) => match (body, has_query) {
            (Some(Body::Json), false) => ("put", JSON),
            (Some(Body::Json), true) => ("put_with_query", JSON),
            (None, false) => ("put_no_body", NO_BODY),
            (_, _) => unsupported(),
        },
        (HttpMethod::Put, Response::Empty) => match (body, has_query) {
            (Some(Body::Json), false) => ("put_void", JSON),
            (None, false) => ("put_void_no_body", NO_BODY),
            (_, _) => unsupported(),
        },
        (HttpMethod::Post, Response::OctetStream | Response::Wildcard)
        | (
            HttpMethod::Put,
            Response::Text | Response::Xml | Response::OctetStream | Response::Wildcard,
        ) => unsupported(),
    };
    HelperCall { name, body_args }
}

/// Emit the helper call that ends the method, unwrapping the JSON envelope
/// (for example `{ "about": { .. } }`) when the response has one.
fn emit_call(out: &mut String, ep: &Endpoint, mode: &EmitMode<'_>, header_arg: &str, stream: bool) {
    let HelperCall { name, body_args } = select_helper(ep, stream);
    let client = match mode {
        EmitMode::Static | EmitMode::Client(_) => "self.client",
        EmitMode::Dynamic(_) => "self.client.inner()",
    };
    let query_arg = if ep.query_params.is_empty() {
        ""
    } else {
        ", &query"
    };
    let path_expr = path_expr(ep);
    let call = format!("{client}.{name}({path_expr}, {header_arg}{body_args}{query_arg}).await");

    match (&ep.response_inner, &ep.response_field) {
        (Some(inner), Some(field)) => {
            let types = mode.types_path();
            let entity = ep.response_type.as_deref().unwrap_or(inner);
            out.push_str(&format!(
                "        let wrapper: {types}::{entity} = {call}?;\n        Ok(wrapper.{field}.unwrap_or_default())\n"
            ));
        }
        _ => out.push_str(&format!("        {call}\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_type::ResponseBodyKind;
    use crate::parser::{Endpoint, HttpMethod, PathParam};

    fn inline_json_endpoint() -> Endpoint {
        Endpoint {
            method: HttpMethod::Get,
            path: "/process-groups/{id}/download".to_string(),
            fn_name: "export_process_group".to_string(),
            raw_operation_id: "exportProcessGroup".to_string(),
            doc: Some("Exports a process group snapshot.".to_string()),
            description: None,
            path_params: vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            request_type: None,
            body_kind: None,
            body_doc: None,
            multipart_fields: Vec::new(),
            response_type: None,
            response_inner: None,
            response_field: None,
            response_kind: ResponseBodyKind::Json {
                schema_ref: "serde_json::Value".to_string(),
            },
            query_params: vec![],
            header_params: vec![],
            success_responses: vec![],
            error_responses: vec![],
            security: None,
        }
    }

    #[test]
    fn response_type_for_inline_json_is_value() {
        let ep = inline_json_endpoint();
        let rt = response_return_type(&ep, "crate::dynamic::types", false);
        assert_eq!(rt, "serde_json::Value");
    }

    #[test]
    fn response_type_for_stream_only_applies_to_bytes() {
        let mut ep = inline_json_endpoint();
        ep.response_kind = ResponseBodyKind::OctetStream;
        assert_eq!(
            response_return_type(&ep, "crate::dynamic::types", true),
            "crate::BytesStream"
        );
        assert_eq!(
            response_return_type(&ep, "crate::dynamic::types", false),
            "Vec<u8>"
        );
    }

    #[test]
    fn inline_json_get_uses_a_json_helper() {
        use crate::parser::{QueryParam, QueryParamType};
        let mut ep = inline_json_endpoint();
        assert_eq!(select_helper(&ep, false).name, "get");

        ep.query_params = vec![QueryParam {
            name: "includeReferencedServices".to_string(),
            rust_name: "include_referenced_services".to_string(),
            required: false,
            ty: QueryParamType::Bool,
            doc: None,
            enum_type_name: None,
        }];
        assert_eq!(select_helper(&ep, false).name, "get_with_query");
    }

    #[test]
    fn static_emitter_encodes_path_params() {
        let ep = Endpoint {
            fn_name: "get_processor".to_string(),
            path: "/processors/{id}".to_string(),
            method: HttpMethod::Get,
            path_params: vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            ..inline_json_endpoint()
        };
        let mut out = String::new();
        emit_method(&ep, &EmitMode::Static, &mut out);
        assert!(
            out.contains("crate::url::encode_path_segment(id)"),
            "static emitter must wrap path params in encode_path_segment; got:\n{out}"
        );
        assert!(
            !out.contains("/processors/{id}\")"),
            "static emitter must not emit raw {{id}} into the format string; got:\n{out}"
        );
    }

    #[test]
    fn dynamic_emitter_encodes_path_params() {
        let ep = Endpoint {
            fn_name: "get_processor".to_string(),
            path: "/processors/{id}".to_string(),
            method: HttpMethod::Get,
            path_params: vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            ..inline_json_endpoint()
        };
        let endpoint_versions = crate::canonical::VersionSet::new();
        let query_param_versions = std::collections::BTreeMap::new();
        let ctx = DynamicMethodCtx {
            endpoint_versions: &endpoint_versions,
            query_param_versions: &query_param_versions,
            endpoint_variant: "GetProcessor".to_string(),
        };
        let mut out = String::new();
        emit_method(&ep, &EmitMode::Dynamic(ctx), &mut out);
        assert!(
            out.contains("crate::url::encode_path_segment(id)"),
            "dynamic emitter must wrap path params in encode_path_segment; got:\n{out}"
        );
        assert!(
            !out.contains("/processors/{id}\""),
            "dynamic emitter must not emit raw {{id}} into the path; got:\n{out}"
        );
    }

    fn multi_segment_endpoint() -> Endpoint {
        Endpoint {
            fn_name: "get_access_policy_for_resource".to_string(),
            path: "/policies/{action}/{resource}".to_string(),
            method: HttpMethod::Get,
            path_params: vec![
                PathParam {
                    name: "action".to_string(),
                    doc: None,
                    multi_segment: false,
                },
                PathParam {
                    name: "resource".to_string(),
                    doc: None,
                    multi_segment: true,
                },
            ],
            ..inline_json_endpoint()
        }
    }

    #[test]
    fn static_emitter_uses_multi_segment_for_pattern_params() {
        let mut out = String::new();
        emit_method(&multi_segment_endpoint(), &EmitMode::Static, &mut out);
        // Single-segment param keeps the slash-encoding helper.
        assert!(
            out.contains("crate::url::encode_path_segment(action)"),
            "action must use encode_path_segment; got:\n{out}"
        );
        // Multi-segment param must preserve its slashes.
        assert!(
            out.contains("crate::url::encode_path_multi_segment(resource)"),
            "resource must use encode_path_multi_segment; got:\n{out}"
        );
    }

    #[test]
    fn dynamic_emitter_uses_multi_segment_for_pattern_params() {
        let endpoint_versions = crate::canonical::VersionSet::new();
        let query_param_versions = std::collections::BTreeMap::new();
        let ctx = DynamicMethodCtx {
            endpoint_versions: &endpoint_versions,
            query_param_versions: &query_param_versions,
            endpoint_variant: "GetAccessPolicyForResource".to_string(),
        };
        let mut out = String::new();
        emit_method(&multi_segment_endpoint(), &EmitMode::Dynamic(ctx), &mut out);
        assert!(
            out.contains("crate::url::encode_path_segment(action)"),
            "action must use encode_path_segment; got:\n{out}"
        );
        assert!(
            out.contains("crate::url::encode_path_multi_segment(resource)"),
            "resource must use encode_path_multi_segment; got:\n{out}"
        );
    }

    #[test]
    fn dynamic_emitter_does_not_emit_tracing_debug() {
        let ep = inline_json_endpoint();
        let endpoint_versions = crate::canonical::VersionSet::new();
        let query_param_versions = std::collections::BTreeMap::new();
        let ctx = DynamicMethodCtx {
            endpoint_versions: &endpoint_versions,
            query_param_versions: &query_param_versions,
            endpoint_variant: "ExportProcessGroup".to_string(),
        };
        let mut out = String::new();
        emit_method(&ep, &EmitMode::Dynamic(ctx), &mut out);
        assert!(
            !out.contains("tracing::debug!"),
            "dynamic emitter must not emit tracing::debug!, because \
             build_request in client.rs already logs the request. Got:\n{out}"
        );
    }

    #[test]
    fn dynamic_get_unit_with_query_uses_explicit_arm() {
        use crate::parser::{QueryParam, QueryParamType};
        let ep = Endpoint {
            fn_name: "void_get".to_string(),
            path: "/foo".to_string(),
            method: HttpMethod::Get,
            response_kind: ResponseBodyKind::Empty,
            query_params: vec![QueryParam {
                name: "q".to_string(),
                rust_name: "q".to_string(),
                required: true,
                ty: QueryParamType::Str,
                enum_type_name: None,
                doc: None,
            }],
            ..inline_json_endpoint()
        };
        let endpoint_versions = crate::canonical::VersionSet::new();
        let query_param_versions = std::collections::BTreeMap::new();
        let ctx = DynamicMethodCtx {
            endpoint_versions: &endpoint_versions,
            query_param_versions: &query_param_versions,
            endpoint_variant: "VoidGet".to_string(),
        };
        let mut out = String::new();
        emit_method(&ep, &EmitMode::Dynamic(ctx), &mut out);
        // Explicit GET-with-query arm: real query is passed (NOT the &[] catch-all stub).
        assert!(
            out.contains("get_void_with_query(\"/foo\",") && out.contains(", &query)"),
            "dynamic GET unit-with-query must dispatch via the explicit arm with &query, \
             not the &[] catch-all stub. Got:\n{out}"
        );
        assert!(
            !out.contains(", &[]).await"),
            "dynamic emitter must not emit the &[] catch-all stub for unit-return endpoints. Got:\n{out}"
        );
    }

    #[test]
    fn dynamic_emitter_skips_form_encoded() {
        use crate::parser::RequestBodyKind;
        let ep = Endpoint {
            fn_name: "create_token".to_string(),
            path: "/access/token".to_string(),
            method: HttpMethod::Post,
            body_kind: Some(RequestBodyKind::FormEncoded),
            ..inline_json_endpoint()
        };
        let endpoint_versions = crate::canonical::VersionSet::new();
        let query_param_versions = std::collections::BTreeMap::new();
        let ctx = DynamicMethodCtx {
            endpoint_versions: &endpoint_versions,
            query_param_versions: &query_param_versions,
            endpoint_variant: "CreateToken".to_string(),
        };
        let mut out = String::new();
        emit_method(&ep, &EmitMode::Dynamic(ctx), &mut out);
        assert!(
            out.is_empty(),
            "dynamic emitter must skip FormEncoded endpoints (manual handling \
             like NifiClient::login). Got:\n{out}"
        );
    }
}
