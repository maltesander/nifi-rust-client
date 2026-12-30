//! Shared method-body emitter used by both static (`emit::api`) and
//! dynamic (`emit::dynamic::api`) emitters. Consolidates doc-comment
//! emission, path-building, query-param serialization, header-arg
//! threading, HTTP helper dispatch, and response-type conversion.
//!
//! Divergence between static and dynamic lives in `EmitMode` and is
//! gated on `match mode` inside the helpers.

use std::collections::BTreeMap;

use crate::canonical::VersionSet;
use crate::parser::{
    Endpoint, HttpMethod, MultipartField, MultipartFieldType, PathParam, QueryParam,
};
use crate::util::escape_keyword;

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

/// Extra per-endpoint context the dynamic emitter needs that isn't
/// available from the plain `Endpoint` struct: the set of NiFi
/// versions that declare this endpoint, the per-query-param version
/// set (so optional params only available in a subset of versions
/// can be guarded), and the canonical `Endpoint::FOO` variant name
/// used by the runtime availability check.
pub struct DynamicMethodCtx<'a> {
    pub endpoint_versions: &'a VersionSet,
    pub query_param_versions: &'a BTreeMap<String, VersionSet>,
    pub endpoint_variant: String,
    pub method_lit: &'static str,
}

/// Selects whether the emitted method body targets a static
/// per-version resource struct or the dynamic-mode resource struct.
pub enum EmitMode<'a> {
    /// Static per-version emission. Type-path rewriting is handled
    /// after the fact by `emit_api_with_prefix` via a string replace,
    /// so no version or prefix fields are needed here.
    Static,
    /// Dynamic-mode emission.
    Dynamic(DynamicMethodCtx<'a>),
}

impl EmitMode<'_> {
    /// Module path of the DTOs the emitted code refers to.
    fn types_path(&self) -> &'static str {
        match self {
            EmitMode::Static => "crate::types",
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
    // Form-encoded endpoints require manual implementations
    // (e.g. NifiClient::login) — skip them in BOTH modes.
    // AGENTS.md "Strict parsing & content-type allow-list" pins this.
    if ep.body_kind == Some(crate::parser::RequestBodyKind::FormEncoded) {
        return;
    }

    if let Some(doc) = &ep.doc {
        if stream {
            out.push_str("    /// Streaming variant: yields body chunks as they arrive instead of buffering the whole response.\n    ///\n");
        }
        out.push_str(&format!("    /// {doc}\n"));
        if let Some(desc) = &ep.description {
            out.push_str("    ///\n");
            for line in desc.lines() {
                out.push_str(&format!("    /// {line}\n"));
            }
        }
        out.push_str(&format!(
            "    ///\n    /// Calls `{} /nifi-api{}`.\n",
            method_str(&ep.method),
            ep.path
        ));
        emit_param_docs(out, ep, None);
        emit_error_and_permission_docs(out, ep);
    }

    let return_ty = if stream {
        crate::emit::common::response_stream_return_type(match mode {
            EmitMode::Static => "crate",
            EmitMode::Dynamic(_) => "crate",
        })
    } else {
        match mode {
            EmitMode::Static => crate::emit::common::response_return_type(ep, "crate"),
            EmitMode::Dynamic(_) => dynamic_response_type_for(ep, stream),
        }
    };
    let return_result = format!("Result<{return_ty}, NifiError>");

    let path_param_args: String = ep
        .path_params
        .iter()
        .map(|p| match mode {
            EmitMode::Static => format!(", {}: &str", escape_keyword(&p.name)),
            EmitMode::Dynamic(_) => format!(", {}: &str", escape_keyword(&p.name)),
        })
        .collect();

    use crate::parser::RequestBodyKind;
    // No DELETE helper sends a body. Dynamic mode still takes the argument
    // because removing it would change published method signatures.
    let body_arg = match (&ep.body_kind, mode) {
        (_, EmitMode::Static) if ep.method == HttpMethod::Delete => String::new(),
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
            let rust_type = match mode {
                EmitMode::Static => query_param_rust_type_static(qp),
                EmitMode::Dynamic(_) => query_param_rust_type_dynamic(qp),
            };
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

    // Dynamic reorders args: path, query, header, body — but so does static.
    // Dynamic's existing output puts query before header which matches static.
    out.push_str(&format!(
        "    pub async fn {fn_name}(&self{path_param_args}{query_param_args}{header_param_args}{body_arg}) -> {return_result} {{\n",
        fn_name = if stream {
            format!("{}_stream", ep.fn_name)
        } else {
            ep.fn_name.clone()
        },
    ));

    match mode {
        EmitMode::Static => {
            out.push_str(&emit_method_body_static(ep, stream));
        }
        EmitMode::Dynamic(ctx) => {
            emit_method_body_dynamic(ep, ctx, mode, stream, out);
        }
    }

    out.push_str("    }\n\n");
}

/// Appends `# Parameters` rustdoc section for path params (excluding `skip_param`),
/// query params (with their descriptions), and body, if any have descriptions.
fn emit_param_docs(out: &mut String, ep: &Endpoint, skip_param: Option<&str>) {
    let path_docs: Vec<(&str, &str)> = ep
        .path_params
        .iter()
        .filter(|p| skip_param.is_none_or(|s| p.name != s))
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
        out.push_str(&format!("    /// - `{name}`: {doc}\n"));
    }
    for (name, doc) in &query_docs {
        out.push_str(&format!("    /// - `{name}`: {doc}\n"));
    }
    if let Some(doc) = &ep.body_doc
        && ep.request_type.is_some()
    {
        out.push_str(&format!("    /// - `body`: {doc}\n"));
    }
}

/// Appends `# Returns`, `# Errors`, and `# Permissions` rustdoc sections.
fn emit_error_and_permission_docs(out: &mut String, ep: &Endpoint) {
    if !ep.success_responses.is_empty() {
        out.push_str("    ///\n    /// # Returns\n");
        for (code, desc) in &ep.success_responses {
            out.push_str(&format!("    /// - `{code}`: {desc}\n"));
        }
    }

    if !ep.error_responses.is_empty() {
        out.push_str("    ///\n    /// # Errors\n");
        for (code, desc) in &ep.error_responses {
            out.push_str(&format!("    /// - `{code}`: {desc}\n"));
        }
    }

    if let Some(policies) = &ep.security {
        out.push_str("    ///\n    /// # Permissions\n");
        match policies.len() {
            0 => out.push_str("    /// No authentication required.\n"),
            1 => out.push_str(&format!("    /// Requires `{}`.\n", policies[0])),
            _ => {
                for p in policies {
                    out.push_str(&format!("    /// - `{p}`\n"));
                }
            }
        }
    }
}

/// Turn `/processors/{id}/state` into `/processors/{}/state` for use with
/// positional `format!` args. Uses raw OpenAPI param names (no
/// snake-casing) — the emitter passes pre-snake-cased identifiers as
/// arguments separately, so the placeholder name no longer matters once
/// it's stripped to `{}`.
fn positional_path_for_format(path: &str) -> String {
    let mut result = String::new();
    let mut in_brace = false;
    for ch in path.chars() {
        match ch {
            '{' if !in_brace => {
                in_brace = true;
                result.push('{');
            }
            '}' if in_brace => {
                in_brace = false;
                result.push('}');
            }
            _ if in_brace => { /* skip placeholder name */ }
            _ => result.push(ch),
        }
    }
    result
}

fn normalize_path_for_format(path: &str) -> String {
    // Replace {camelCase-param-name} with {snake_case_param_name}
    let mut result = String::new();
    let mut brace_content = String::new();
    let mut in_brace = false;
    for ch in path.chars() {
        match ch {
            '{' => {
                in_brace = true;
                brace_content.clear();
            }
            '}' if in_brace => {
                in_brace = false;
                let normalized = camel_hyphen_to_snake(&brace_content);
                result.push('{');
                result.push_str(&normalized);
                result.push('}');
            }
            _ if in_brace => brace_content.push(ch),
            _ => result.push(ch),
        }
    }
    result
}

fn camel_hyphen_to_snake(s: &str) -> String {
    let hyphen_to_underscore = s.replace('-', "_");
    let mut out = String::new();
    for (i, ch) in hyphen_to_underscore.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

fn query_param_rust_type_static(qp: &QueryParam) -> String {
    use crate::parser::QueryParamType;
    match &qp.ty {
        QueryParamType::Str => "&str".to_string(),
        QueryParamType::Bool => "bool".to_string(),
        QueryParamType::I32 => "i32".to_string(),
        QueryParamType::I64 => "i64".to_string(),
        QueryParamType::F64 => "f64".to_string(),
        QueryParamType::Enum(_) => {
            // Use the named enum type (will be defined in the types module)
            let type_name = qp
                .enum_type_name
                .as_deref()
                .expect("enum param must have type name");
            format!("crate::types::{type_name}")
        }
    }
}

fn query_param_rust_type_dynamic(qp: &QueryParam) -> String {
    use crate::parser::QueryParamType::*;
    match &qp.ty {
        Str => "&str".to_string(),
        Bool => "bool".to_string(),
        I32 => "i32".to_string(),
        I64 => "i64".to_string(),
        F64 => "f64".to_string(),
        Enum(_) => qp
            .enum_type_name
            .as_ref()
            .map(|n| format!("crate::dynamic::types::{n}"))
            .unwrap_or_else(|| "&str".to_string()),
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

// ───────────────────────────── Static body ─────────────────────────────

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

fn emit_method_body_static(ep: &Endpoint, stream: bool) -> String {
    let path_expr = if ep.path_params.is_empty() {
        format!("\"{}\"", ep.path)
    } else {
        // Replace `{name}` placeholders with `{}` and supply each value
        // wrapped in the URL helper so a `/` or `?` in the value cannot
        // reshape the URL. Multi-segment params (slash-permitting OpenAPI
        // `pattern`, e.g. policy `{resource}`) keep their slashes.
        let positional_path = positional_path_for_format(&ep.path);
        let args: Vec<String> = ep
            .path_params
            .iter()
            .map(|p| {
                format!(
                    "crate::url::{}({})",
                    path_encode_fn(p),
                    escape_keyword(&p.name)
                )
            })
            .collect();
        format!("&format!(\"{positional_path}\", {})", args.join(", "))
    };

    let mut out = String::new();
    if !ep.query_params.is_empty() {
        out.push_str("        let mut query: Vec<(&str, String)> = vec![];\n");
        for qp in &ep.query_params {
            let rust_name = escape_keyword(&qp.rust_name);
            let name = &qp.name;
            if qp.required {
                out.push_str(&format!(
                    "        query.push((\"{name}\", {rust_name}.to_string()));\n"
                ));
            } else {
                out.push_str(&format!(
                    "        if let Some(v) = {rust_name} {{ query.push((\"{name}\", v.to_string())); }}\n"
                ));
            }
        }
    }
    let (headers_prelude, header_arg) = emit_headers_setup(ep, "        ");
    out.push_str(&headers_prelude);
    out.push_str(&multipart_fields_preamble(&ep.multipart_fields, "        "));
    emit_call(
        &mut out,
        ep,
        &EmitMode::Static,
        &path_expr,
        &header_arg,
        stream,
    );
    out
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
fn emit_call(
    out: &mut String,
    ep: &Endpoint,
    mode: &EmitMode<'_>,
    path_expr: &str,
    header_arg: &str,
    stream: bool,
) {
    let HelperCall { name, body_args } = select_helper(ep, stream);
    let client = match mode {
        EmitMode::Static => "self.client",
        EmitMode::Dynamic(_) => "self.client.inner()",
    };
    let query_arg = if ep.query_params.is_empty() {
        ""
    } else {
        ", &query"
    };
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

// ──────────────────────────── Dynamic body ────────────────────────────

fn dynamic_response_type_for(ep: &Endpoint, stream: bool) -> String {
    use crate::content_type::ResponseBodyKind;
    match (&ep.response_kind, &ep.response_inner, &ep.response_type) {
        (ResponseBodyKind::Empty, _, _) => "()".to_string(),
        (ResponseBodyKind::Text | ResponseBodyKind::Xml, _, _) => "String".to_string(),
        (ResponseBodyKind::OctetStream | ResponseBodyKind::Wildcard, _, _) if stream => {
            "crate::BytesStream".to_string()
        }
        (ResponseBodyKind::OctetStream | ResponseBodyKind::Wildcard, _, _) => "Vec<u8>".to_string(),
        (_, Some(inner), _) => format!("crate::dynamic::types::{inner}"),
        (_, _, Some(rt)) => format!("crate::dynamic::types::{rt}"),
        // Inline-schema JSON response (e.g. an OpenAPI response with
        // `application/json` + an inline schema like `{"type": "string"}`).
        // The parser leaves response_inner/response_type unset because there
        // is no named schema to resolve; the response is still deserializable
        // JSON, so route it through the opaque serde_json::Value.
        (ResponseBodyKind::Json { .. }, None, None) => "serde_json::Value".to_string(),
    }
}

fn emit_method_body_dynamic(
    ep: &Endpoint,
    ctx: &DynamicMethodCtx<'_>,
    mode: &EmitMode<'_>,
    stream: bool,
    out: &mut String,
) {
    // 1. require_endpoint prelude
    out.push_str(&format!(
        "        self.client.require_endpoint(Endpoint::{variant}).await?;\n",
        variant = ctx.endpoint_variant,
    ));

    // 2. Path binding — always a local `let path` variable.
    //
    // The spec path template uses the *raw* OpenAPI param name
    // (e.g. `{componentId}`, `{drop-request-id}`), but `PathParam::name`
    // is snake_cased by the parser. Normalize the template so its
    // placeholders match the snake_case keys we emit below — otherwise
    // `.replace(...)` silently fails to substitute and the URL is sent
    // to NiFi with a literal `{componentId}` segment.
    let normalized_path = normalize_path_for_format(&ep.path);
    let mut path_expr = format!("\"{normalized_path}\".to_string()");
    for pp in &ep.path_params {
        let placeholder = format!("{{{}}}", pp.name);
        let value = escape_keyword(&pp.name);
        // Wrap each substitution in the URL helper so a `/` or `?` in the
        // param value cannot reshape the URL. Multi-segment params
        // (slash-permitting OpenAPI `pattern`) keep their slashes.
        let encode_fn = path_encode_fn(pp);
        path_expr =
            format!("{path_expr}.replace(\"{placeholder}\", &crate::url::{encode_fn}({value}))");
    }
    out.push_str(&format!("        let path = {path_expr};\n"));

    // 3. Query vec
    let has_query = !ep.query_params.is_empty();
    if has_query {
        out.push_str("        let mut query: Vec<(&str, String)> = Vec::new();\n");
        for qp in &ep.query_params {
            emit_query_push_dynamic(out, ep, ctx, qp);
        }
    }

    // 4. Header setup
    let header_arg = emit_headers_setup_dynamic(out, ep);

    // 4.5. Multipart form fields (only for Multipart endpoints with
    // non-file schema properties). Built before the dispatch call so
    // `fields` is in scope for the dispatch step.
    if matches!(
        ep.body_kind,
        Some(crate::parser::RequestBodyKind::Multipart)
    ) {
        out.push_str(&multipart_fields_preamble(&ep.multipart_fields, "        "));
    }

    // (Tracing is emitted by client.rs::build_request — exactly one
    // request-side debug line per call. Per AGENTS.md "Client Design",
    // helpers and emitted methods must NOT add their own debug lines.)

    // 5. Dispatch
    emit_call(out, ep, mode, "&path", &header_arg, stream);
}

fn emit_headers_setup_dynamic(out: &mut String, ep: &Endpoint) -> String {
    let (prelude, header_arg) = emit_headers_setup(ep, "        ");
    out.push_str(&prelude);
    header_arg
}

fn emit_query_push_dynamic(
    out: &mut String,
    _ep: &Endpoint,
    ctx: &DynamicMethodCtx<'_>,
    qp: &QueryParam,
) {
    let qp_versions = ctx
        .query_param_versions
        .get(&qp.name)
        .cloned()
        .unwrap_or_else(|| ctx.endpoint_versions.clone());
    let needs_guard = qp_versions != *ctx.endpoint_versions;

    let escaped_rust_name = escape_keyword(&qp.rust_name);
    let to_string_expr = format!("{escaped_rust_name}.to_string()");

    if qp.required {
        if needs_guard {
            emit_guard(out, ctx, &qp.name, &qp_versions, "        ");
        }
        out.push_str(&format!(
            "        query.push((\"{name}\", {value}));\n",
            name = qp.name,
            value = to_string_expr,
        ));
    } else {
        out.push_str(&format!(
            "        if let Some({n}) = {n} {{\n",
            n = escaped_rust_name
        ));
        if needs_guard {
            emit_guard(out, ctx, &qp.name, &qp_versions, "            ");
        }
        out.push_str(&format!(
            "            query.push((\"{name}\", {value}));\n",
            name = qp.name,
            value = to_string_expr,
        ));
        out.push_str("        }\n");
    }
}

/// Emit a runtime `UnsupportedQueryParam` guard for `param`.
///
/// `indent` is the prefix for the outermost guard lines (e.g. `"        "` for 8
/// spaces when at statement level, `"            "` for 12 spaces when nested
/// inside an `if let Some(…)` block).
fn emit_guard(
    out: &mut String,
    ctx: &DynamicMethodCtx<'_>,
    param: &str,
    versions: &VersionSet,
    indent: &str,
) {
    let variant = &ctx.endpoint_variant;
    let supported: Vec<String> = versions
        .to_vec()
        .into_iter()
        .map(|v| format!("\"{v}\".to_string()"))
        .collect();
    let inner = format!("{indent}    ");
    out.push_str(&format!(
        "{indent}let __detected = self.client.detected_version_str();\n\
         {indent}if !crate::dynamic::availability::query_param_supported(Endpoint::{variant}, \"{param}\", &__detected) {{\n"
    ));
    out.push_str(&format!(
        "{inner}return Err(NifiError::UnsupportedQueryParam {{ endpoint: Endpoint::{variant}.as_str(), param: \"{param}\", detected_version: __detected, supported_in: vec![{}] }});\n",
        supported.join(", "),
    ));
    out.push_str(&format!("{indent}}}\n"));
}

fn method_str(m: &HttpMethod) -> &'static str {
    match m {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Delete => "DELETE",
    }
}

#[cfg(test)]
mod emit_fix_inline_json_tests {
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
    fn dynamic_response_type_for_inline_json_is_value() {
        let ep = inline_json_endpoint();
        let rt = dynamic_response_type_for(&ep, false);
        assert_eq!(rt, "serde_json::Value");
    }

    #[test]
    fn dynamic_response_type_for_stream_only_applies_to_bytes() {
        let mut ep = inline_json_endpoint();
        ep.response_kind = ResponseBodyKind::OctetStream;
        assert_eq!(dynamic_response_type_for(&ep, true), "crate::BytesStream");
        assert_eq!(dynamic_response_type_for(&ep, false), "Vec<u8>");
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
            method_lit: "GET",
        };
        let mut out = String::new();
        emit_method(&ep, &EmitMode::Dynamic(ctx), &mut out);
        assert!(
            out.contains("crate::url::encode_path_segment(id)"),
            "dynamic emitter must wrap path params in encode_path_segment; got:\n{out}"
        );
        assert!(
            !out.contains(".replace(\"{id}\", id)"),
            "dynamic emitter must not pass raw `id` to .replace; got:\n{out}"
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
            method_lit: "GET",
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
            method_lit: "GET",
        };
        let mut out = String::new();
        emit_method(&ep, &EmitMode::Dynamic(ctx), &mut out);
        assert!(
            !out.contains("tracing::debug!"),
            "dynamic emitter must NOT emit tracing::debug! — build_request \
             in client.rs is the single request-side debug source. Got:\n{out}"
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
            method_lit: "GET",
        };
        let mut out = String::new();
        emit_method(&ep, &EmitMode::Dynamic(ctx), &mut out);
        // Explicit GET-with-query arm: real query is passed (NOT the &[] catch-all stub).
        assert!(
            out.contains("get_void_with_query(&path,") && out.contains(", &query)"),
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
            method_lit: "POST",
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
