use std::collections::HashSet;

use crate::canonical::CanonicalSpec;
use crate::content_type::{RequestBodyKind, ResponseBodyKind};
use crate::emit::client::api::newest_tag;
use crate::emit::client::index::{VersionIndex, with_version_line};
use crate::non_additive_overrides::NonAdditiveOverrides;
use crate::parser::{Endpoint, HttpMethod, PathParam, QueryParam, QueryParamType, TagGroup};
use crate::util::{camel_to_snake, format_source};

/// Emit all generated CLI code: the commands for every endpoint that some
/// supported version has, just like the methods of the client.
///
/// Returns a `Vec<(filename, source)>`, currently a single
/// `"generated_cli.rs"` file containing all generated CLI code.
pub fn emit_cli(
    canonical: &CanonicalSpec,
    overrides: &NonAdditiveOverrides,
) -> Vec<(String, String)> {
    let index = VersionIndex::new(canonical, overrides);

    let mut out = String::new();

    out.push_str("// Auto-generated, do not edit\n");
    out.push_str("use serde_json::Value;\n\n");

    // Collect tags that have at least one emittable endpoint
    let tags = merged_tags(&index);
    let emittable_tags: Vec<&TagGroup> =
        tags.iter().filter(|t| has_emittable_endpoints(t)).collect();

    // --- GeneratedResource enum ---
    emit_resource_enum(&mut out, &emittable_tags);

    // --- Top-level dispatch ---
    emit_top_dispatch(&mut out, &emittable_tags);

    // --- Per-tag code ---
    for tag in &emittable_tags {
        emit_tag_code(&mut out, tag);
    }

    let formatted = format_source(&out);
    vec![("generated_cli.rs".to_string(), formatted)]
}

/// The tags with the endpoints of all versions, in the order of the newest spec.
/// What only older versions have comes last.
fn merged_tags(index: &VersionIndex<'_>) -> Vec<TagGroup> {
    let mut merged: Vec<TagGroup> = Vec::new();
    let mut seen = HashSet::new();
    let newest_first = index.specs.iter().rev().flat_map(|spec| &spec.tags);
    for ep in newest_first.flat_map(|tag| &tag.endpoints) {
        if !seen.insert((&ep.path, ep.method.as_str())) {
            continue;
        }
        let indexed = index
            .endpoints
            .iter()
            .find(|i| i.endpoint.path == ep.path && i.endpoint.method == ep.method)
            .expect("the index has every endpoint");
        let mut endpoint = indexed.endpoint.clone();
        endpoint.doc = with_version_line(endpoint.doc, indexed.version_line.clone());
        match merged.iter_mut().find(|t| t.tag == indexed.tag) {
            Some(group) => group.endpoints.push(endpoint),
            None => merged.push(TagGroup {
                endpoints: vec![endpoint],
                ..newest_tag(index, indexed.tag).clone()
            }),
        }
    }
    merged
}

/// Returns true if the tag has any non-form-encoded endpoints.
fn has_emittable_endpoints(tag: &TagGroup) -> bool {
    tag.endpoints.iter().any(|ep| !is_skipped_body_kind(ep))
}

fn is_skipped_body_kind(ep: &Endpoint) -> bool {
    matches!(
        ep.body_kind,
        Some(RequestBodyKind::FormEncoded)
            | Some(RequestBodyKind::OctetStream)
            | Some(RequestBodyKind::Multipart)
    )
}

/// The resource name used in CLI subcommand variants, e.g. `Processors`.
fn resource_name(tag: &TagGroup) -> String {
    tag.struct_name.clone()
}

fn emit_resource_enum(out: &mut String, tags: &[&TagGroup]) {
    out.push_str("/// Resource subcommands\n");
    out.push_str("#[derive(clap::Subcommand)]\n");
    out.push_str("pub enum GeneratedResource {\n");
    for tag in tags {
        let variant = resource_name(tag);
        if let Some(doc) = first_tag_doc(tag) {
            out.push_str(&format!("    /// {}\n", escape_doc(&doc)));
        }
        out.push_str(&format!("    #[command(name = \"{}\")]\n", tag.module_name));
        out.push_str(&format!(
            "    {variant} {{\n        #[command(subcommand)]\n        command: {variant}Command,\n    }},\n"
        ));
    }
    out.push_str("}\n\n");
}

fn first_tag_doc(tag: &TagGroup) -> Option<String> {
    Some(format!("Manage {} resources", resource_name(tag)))
}

fn emit_top_dispatch(out: &mut String, tags: &[&TagGroup]) {
    out.push_str("pub async fn dispatch_generated(\n");
    out.push_str("    resource: GeneratedResource,\n");
    out.push_str("    client: &nifi_rust_client::NifiClient,\n");
    out.push_str("    ctx: &crate::dry_run::CliCtx<'_>,\n");
    out.push_str(") -> Result<crate::output::CliOutput, crate::error::CliError> {\n");
    out.push_str("    match resource {\n");
    for tag in tags {
        let variant = resource_name(tag);
        let dispatch_fn = format!("dispatch_{}", tag.module_name);
        out.push_str(&format!(
            "        GeneratedResource::{variant} {{ command }} => {dispatch_fn}(command, client, ctx).await,\n"
        ));
    }
    out.push_str("    }\n");
    out.push_str("}\n\n");
}

fn emit_tag_code(out: &mut String, tag: &TagGroup) {
    let variant_base = resource_name(tag);

    out.push_str(&format!("// === {} ===\n\n", variant_base));

    // Command entries, one per emittable endpoint. Command name is derived
    // from `fn_name` (kebab-case), which is guaranteed unique per tag by
    // `naming::check_collisions`, so no deduplication pass is needed.
    let mut commands: Vec<CommandEntry> = Vec::new();
    for ep in &tag.endpoints {
        if is_skipped_body_kind(ep) {
            continue;
        }
        let cmd_name = ep.fn_name.replace('_', "-");
        let variant_name = pascal_case(&ep.fn_name);
        let args_name = format!("{variant_base}{variant_name}Args");
        commands.push(CommandEntry {
            command_name: cmd_name,
            variant_name,
            args_name,
            endpoint: ep,
        });
    }

    // --- Command enum ---
    out.push_str("#[derive(clap::Subcommand)]\n");
    out.push_str(&format!("pub enum {variant_base}Command {{\n"));
    for cmd in &commands {
        if let Some(doc) = &cmd.endpoint.doc {
            out.push_str(&format!("    /// {}\n", escape_doc(doc)));
        }
        out.push_str(&format!(
            "    #[command(name = \"{}\")]\n",
            cmd.command_name
        ));
        out.push_str(&format!("    {}({}),\n", cmd.variant_name, cmd.args_name));
    }
    out.push_str("}\n\n");

    // --- Args structs ---
    for cmd in &commands {
        emit_args_struct(out, cmd);
    }

    // --- Dispatch function ---
    let dispatch_fn = format!("dispatch_{}", tag.module_name);
    out.push_str(&format!("async fn {dispatch_fn}(\n"));
    out.push_str(&format!("    command: {variant_base}Command,\n"));
    out.push_str("    client: &nifi_rust_client::NifiClient,\n");
    out.push_str("    ctx: &crate::dry_run::CliCtx<'_>,\n");
    out.push_str(") -> Result<crate::output::CliOutput, crate::error::CliError> {\n");
    out.push_str("    match command {\n");
    for cmd in &commands {
        let handler = handler_fn_name(&tag.module_name, &cmd.command_name);
        out.push_str(&format!(
            "        {variant_base}Command::{}(args) => {handler}(args, client, ctx).await,\n",
            cmd.variant_name
        ));
    }
    out.push_str("    }\n");
    out.push_str("}\n\n");

    // --- Handler functions ---
    for cmd in &commands {
        emit_handler(out, tag, cmd);
    }
}

struct CommandEntry<'a> {
    command_name: String,
    variant_name: String,
    args_name: String,
    endpoint: &'a Endpoint,
}

fn emit_args_struct(out: &mut String, cmd: &CommandEntry<'_>) {
    let ep = cmd.endpoint;
    out.push_str("#[derive(clap::Args)]\n");
    out.push_str(&format!("pub struct {} {{\n", cmd.args_name));

    // Path params, all positional, in declaration order.
    for pp in &ep.path_params {
        if let Some(doc) = &pp.doc {
            out.push_str(&format!("    /// {}\n", escape_doc(doc)));
        }
        out.push_str(&format!("    pub {}: String,\n", rust_ident(&pp.name)));
    }

    // Query params as --flags
    for qp in &ep.query_params {
        if let Some(doc) = &qp.doc {
            out.push_str(&format!("    /// {}\n", escape_doc(doc)));
        }
        let attr = query_arg_attr(qp);
        let rust_type = cli_query_type(&qp.ty);
        let field = rust_ident(&qp.rust_name);
        if qp.required {
            out.push_str(&format!("    {attr}\n    pub {field}: {rust_type},\n"));
        } else {
            out.push_str(&format!(
                "    {attr}\n    pub {field}: Option<{rust_type}>,\n"
            ));
        }
    }

    // Header params as --flags (e.g. --filename, --range)
    for hp in &ep.header_params {
        if let Some(doc) = &hp.doc {
            out.push_str(&format!("    /// {}\n", escape_doc(doc)));
        }
        let flag_name = hp.rust_name.replace('_', "-");
        let field = rust_ident(&hp.rust_name);
        if hp.required {
            out.push_str(&format!(
                "    #[arg(long = \"{flag_name}\")]\n    pub {field}: String,\n",
            ));
        } else {
            out.push_str(&format!(
                "    #[arg(long = \"{flag_name}\")]\n    pub {field}: Option<String>,\n",
            ));
        }
    }

    // Body args for POST/PUT with request_type
    if ep.request_type.is_some() && (ep.method == HttpMethod::Post || ep.method == HttpMethod::Put)
    {
        out.push_str("    /// Request body as JSON string\n");
        out.push_str("    #[arg(long = \"body\")]\n");
        out.push_str("    pub body: Option<String>,\n");
        out.push_str("    /// Path to a file containing the request body JSON\n");
        out.push_str("    #[arg(long = \"body-file\")]\n");
        out.push_str("    pub body_file: Option<std::path::PathBuf>,\n");
    }

    out.push_str("}\n\n");
}

fn emit_handler(out: &mut String, tag: &TagGroup, cmd: &CommandEntry<'_>) {
    let ep = cmd.endpoint;
    let handler_name = handler_fn_name(&tag.module_name, &cmd.command_name);

    out.push_str(&format!("async fn {handler_name}(\n"));
    out.push_str(&format!("    args: {},\n", cmd.args_name));
    out.push_str("    client: &nifi_rust_client::NifiClient,\n");
    out.push_str("    ctx: &crate::dry_run::CliCtx<'_>,\n");
    out.push_str(") -> Result<crate::output::CliOutput, crate::error::CliError> {\n");

    // Flat API: a single accessor returns the resource struct, then the method
    // is called directly with all path params as regular arguments.
    let api_access = format!("client.{}()", tag.accessor_fn);

    // Body resolution for POST/PUT
    if let Some(req_type) = &ep.request_type
        && (ep.method == HttpMethod::Post || ep.method == HttpMethod::Put)
    {
        out.push_str("    let body_json = crate::body::resolve_body(args.body.as_deref(), args.body_file.as_deref())?;\n");
        out.push_str(&format!(
            "    let body: nifi_rust_client::types::{req_type} = serde_json::from_value(body_json.clone())\n"
        ));
        out.push_str("        .map_err(|e| crate::error::CliError::User(format!(\"invalid request body: {e}\")))?;\n");
    }

    // --- Dry-run branch ---
    emit_path_substitution(out, ep);
    emit_query_pairs(out, ep);
    let method_str = match ep.method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Delete => "DELETE",
    };
    out.push_str("    if ctx.dry_run {\n");
    out.push_str("        let url = crate::dry_run::format_url(ctx.base_url, &substituted_path, &query_pairs)?;\n");
    if ep.request_type.is_some() && (ep.method == HttpMethod::Post || ep.method == HttpMethod::Put)
    {
        out.push_str(&format!(
            "        crate::dry_run::print(&mut std::io::stdout(), {method_str:?}, &url, Some(&body_json))\n"
        ));
    } else {
        out.push_str(&format!(
            "        crate::dry_run::print(&mut std::io::stdout(), {method_str:?}, &url, None)\n"
        ));
    }
    out.push_str("            .map_err(crate::error::CliError::Io)?;\n");
    out.push_str("        return Ok(crate::output::CliOutput::Empty);\n");
    out.push_str("    }\n");

    // --- Confirmation branch (DELETE only) ---
    if ep.method == HttpMethod::Delete {
        let what_expr = emit_confirm_what_expr(&tag.tag, &ep.path_params);
        out.push_str(&format!(
            "    crate::confirm::confirm_destructive(&{what_expr}, ctx)?;\n"
        ));
    }

    // Build method call arguments. All path params are passed in order.
    let mut call_args = Vec::new();
    for pp in &ep.path_params {
        call_args.push(format!("&args.{}", rust_ident(&pp.name)));
    }

    // Query params
    for qp in &ep.query_params {
        let field = rust_ident(&qp.rust_name);
        match &qp.ty {
            QueryParamType::Enum(_) => {
                // clap has already checked the value, see `query_arg_attr`.
                let enum_type = qp
                    .enum_type_name
                    .as_deref()
                    .expect("Enum query param must have enum_type_name");
                let enum_type = format!("nifi_rust_client::types::{enum_type}");
                call_args.push(if qp.required {
                    format!("{enum_type}::from(args.{field}.as_str())")
                } else {
                    format!("args.{field}.as_deref().map({enum_type}::from)")
                });
            }
            QueryParamType::Str => {
                if qp.required {
                    call_args.push(format!("&args.{field}"));
                } else {
                    call_args.push(format!("args.{field}.as_deref()"));
                }
            }
            QueryParamType::Bool => {
                call_args.push(format!("args.{field}"));
            }
            QueryParamType::I32 | QueryParamType::I64 | QueryParamType::F64 => {
                call_args.push(format!("args.{field}"));
            }
        }
    }

    // Header params (e.g. Filename, Range), passed as Option<&str> or &str
    for hp in &ep.header_params {
        let field = rust_ident(&hp.rust_name);
        if hp.required {
            call_args.push(format!("&args.{field}"));
        } else {
            call_args.push(format!("args.{field}.as_deref()"));
        }
    }

    // Body param
    if ep.request_type.is_some() && (ep.method == HttpMethod::Post || ep.method == HttpMethod::Put)
    {
        call_args.push("&body".to_string());
    }

    let args_str = call_args.join(", ");

    let method_name = &ep.fn_name;
    let call = format!("{api_access}.{method_name}({args_str}).await?");
    let returned = match &ep.response_kind {
        ResponseBodyKind::Json { .. } => {
            format!("    crate::output::CliOutput::from_entity(&{call})\n")
        }
        ResponseBodyKind::Text | ResponseBodyKind::Xml => {
            format!("    Ok(crate::output::CliOutput::Text({call}))\n")
        }
        ResponseBodyKind::OctetStream | ResponseBodyKind::Wildcard => {
            format!("    Ok(crate::output::CliOutput::Bytes({call}))\n")
        }
        ResponseBodyKind::Empty => {
            format!("    {call};\n    Ok(crate::output::CliOutput::Empty)\n")
        }
    };
    out.push_str(&returned);

    out.push_str("}\n\n");
}

fn handler_fn_name(module_name: &str, command_name: &str) -> String {
    format!("handle_{}_{}", module_name, command_name.replace('-', "_"))
}

/// The `#[arg]` attribute of a query param. An enum lists its values, so that clap
/// shows them in the help and rejects others.
fn query_arg_attr(qp: &QueryParam) -> String {
    let flag_name = qp.rust_name.replace('_', "-");
    match &qp.ty {
        QueryParamType::Enum(values) => {
            format!("#[arg(long = \"{flag_name}\", value_parser = {values:?})]")
        }
        QueryParamType::Str
        | QueryParamType::Bool
        | QueryParamType::I32
        | QueryParamType::I64
        | QueryParamType::F64 => format!("#[arg(long = \"{flag_name}\")]"),
    }
}

fn cli_query_type(ty: &QueryParamType) -> &'static str {
    match ty {
        QueryParamType::Str => "String",
        QueryParamType::Bool => "bool",
        QueryParamType::I32 => "i32",
        QueryParamType::I64 => "i64",
        QueryParamType::F64 => "f64",
        QueryParamType::Enum(_) => "String",
    }
}

fn pascal_case(s: &str) -> String {
    s.split(['-', '_'])
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                None => String::new(),
                Some(c) => {
                    let mut s = c.to_uppercase().to_string();
                    s.extend(chars);
                    s
                }
            }
        })
        .collect()
}

fn escape_doc(s: &str) -> String {
    s.replace('\n', " ").replace('\r', "")
}

/// Escape Rust keywords so they can be used as identifiers.
fn rust_ident(name: &str) -> String {
    match name {
        "type" | "match" | "move" | "ref" | "self" | "super" | "crate" | "as" | "break"
        | "const" | "continue" | "else" | "enum" | "extern" | "false" | "fn" | "for" | "if"
        | "impl" | "in" | "let" | "loop" | "mod" | "mut" | "pub" | "return" | "static"
        | "struct" | "trait" | "true" | "unsafe" | "use" | "where" | "while" | "async"
        | "await" | "dyn" | "abstract" | "become" | "box" | "do" | "final" | "macro"
        | "override" | "priv" | "typeof" | "unsized" | "virtual" | "yield" | "try" => {
            format!("r#{name}")
        }
        _ => name.to_string(),
    }
}

/// Emit a Rust fragment that builds `let substituted_path: String = ...`
/// with each `{placeholder}` in `ep.path` replaced by the percent-encoded
/// value of the corresponding `args.<field>` at runtime.
fn emit_path_substitution(out: &mut String, ep: &Endpoint) {
    if ep.path_params.is_empty() {
        out.push_str(&format!(
            "    let substituted_path = {:?}.to_string();\n",
            ep.path
        ));
    } else {
        out.push_str(&format!(
            "    let mut substituted_path = {:?}.to_string();\n",
            ep.path
        ));
        for pp in &ep.path_params {
            let placeholder = placeholder(ep, pp);
            let field = rust_ident(&pp.name);
            let encode = if pp.multi_segment {
                "encode_multi_segment"
            } else {
                "encode_segment"
            };
            out.push_str(&format!(
                "    substituted_path = substituted_path.replace({placeholder:?}, &crate::dry_run::{encode}(&args.{field}));\n"
            ));
        }
    }
}

/// The placeholder of a parameter in the path, with its braces. The path has the
/// name from the spec, and the parameter has it in snake_case.
fn placeholder(ep: &Endpoint, param: &PathParam) -> String {
    ep.path
        .split('{')
        .filter_map(|part| Some(part.split_once('}')?.0))
        .find(|name| camel_to_snake(name) == param.name)
        .map(|name| format!("{{{name}}}"))
        .unwrap_or_else(|| panic!("path {} has no placeholder for {}", ep.path, param.name))
}

/// Emit a fragment that builds `let query_pairs: Vec<(&str, String)>` from
/// the args' query params. Required params always push; optional ones push
/// only when `Some`.
fn emit_query_pairs(out: &mut String, ep: &Endpoint) {
    if ep.query_params.is_empty() {
        out.push_str("    let query_pairs: Vec<(&str, String)> = Vec::new();\n");
    } else {
        out.push_str("    let mut query_pairs: Vec<(&str, String)> = Vec::new();\n");
    }
    for qp in &ep.query_params {
        let field = rust_ident(&qp.rust_name);
        let wire_name = &qp.name;
        let value_expr = match &qp.ty {
            QueryParamType::Str => {
                if qp.required {
                    format!("args.{field}.clone()")
                } else {
                    "v.clone()".to_string()
                }
            }
            QueryParamType::Bool
            | QueryParamType::I32
            | QueryParamType::I64
            | QueryParamType::F64 => {
                if qp.required {
                    format!("args.{field}.to_string()")
                } else {
                    "v.to_string()".to_string()
                }
            }
            QueryParamType::Enum(_) => {
                if qp.required {
                    format!("args.{field}.clone()")
                } else {
                    "v.clone()".to_string()
                }
            }
        };
        if qp.required {
            out.push_str(&format!(
                "    query_pairs.push(({wire_name:?}, {value_expr}));\n"
            ));
        } else {
            out.push_str(&format!(
                "    if let Some(v) = &args.{field} {{\n        query_pairs.push(({wire_name:?}, {value_expr}));\n    }}\n"
            ));
        }
    }
}

/// Build the `format!(...)` expression embedded in a DELETE handler's
/// `confirm_destructive` call. To keep the prompt short it names only the
/// first path param, which identifies the main resource.
fn emit_confirm_what_expr(tag_name: &str, path_params: &[PathParam]) -> String {
    match path_params.first() {
        Some(first) => {
            let field = rust_ident(&first.name);
            let param_name = &first.name;
            format!(r#"format!("delete {tag_name} resource '{param_name}={{}}'", args.{field})"#)
        }
        None => format!(r#"format!("delete {tag_name} resource")"#),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::canonicalize;
    use crate::content_type::ResponseBodyKind;
    use crate::parser::{ApiSpec, PathParam, TagGroup};

    fn make_endpoint(
        method: HttpMethod,
        fn_name: &str,
        path: &str,
        path_params: Vec<PathParam>,
        response_type: Option<&str>,
    ) -> Endpoint {
        Endpoint {
            method,
            path: path.to_string(),
            fn_name: fn_name.to_string(),
            raw_operation_id: String::new(),
            doc: Some(format!("Does {fn_name}")),
            description: None,
            path_params,
            request_type: None,
            body_kind: None,
            body_doc: None,
            multipart_fields: Vec::new(),
            response_type: response_type.map(str::to_string),
            response_inner: None,
            response_field: None,
            response_kind: if response_type.is_some() {
                ResponseBodyKind::Json {
                    schema_ref: "test".to_string(),
                }
            } else {
                ResponseBodyKind::Empty
            },
            query_params: vec![],
            header_params: vec![],
            success_responses: vec![],
            error_responses: vec![],
            security: None,
        }
    }

    fn make_tag(tag: &str, endpoints: Vec<Endpoint>) -> TagGroup {
        let module_name = tag.to_lowercase();
        TagGroup {
            tag: tag.to_string(),
            struct_name: tag.to_string(),
            module_name: module_name.clone(),
            accessor_fn: module_name.clone(),
            types: vec![],
            endpoints,
        }
    }

    fn make_spec(tags: Vec<TagGroup>) -> ApiSpec {
        ApiSpec {
            tags,
            all_types: vec![],
        }
    }

    fn emit(spec: ApiSpec) -> Vec<(String, String)> {
        emit_cli(
            &canonicalize(&[("2.8.0".to_string(), spec)]),
            &NonAdditiveOverrides::empty(),
        )
    }

    #[test]
    fn emit_produces_resource_enum() {
        let ep_get = make_endpoint(
            HttpMethod::Get,
            "get_processor",
            "/processors/{id}",
            vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            Some("ProcessorEntity"),
        );
        let ep_delete = make_endpoint(
            HttpMethod::Delete,
            "delete_processor",
            "/processors/{id}",
            vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            None,
        );
        let spec = make_spec(vec![make_tag("Processors", vec![ep_get, ep_delete])]);
        let files = emit(spec);

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, "generated_cli.rs");

        let src = &files[0].1;
        assert!(
            src.contains("GeneratedResource"),
            "missing GeneratedResource enum"
        );
        assert!(src.contains("Processors"), "missing Processors variant");
    }

    #[test]
    fn emit_produces_commands() {
        let ep_get = make_endpoint(
            HttpMethod::Get,
            "get_processor",
            "/processors/{id}",
            vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            Some("ProcessorEntity"),
        );
        let ep_delete = make_endpoint(
            HttpMethod::Delete,
            "delete_processor",
            "/processors/{id}",
            vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            None,
        );
        let spec = make_spec(vec![make_tag("Processors", vec![ep_get, ep_delete])]);
        let files = emit(spec);
        let src = &files[0].1;

        assert!(
            src.contains("ProcessorsCommand"),
            "missing ProcessorsCommand enum"
        );
        // The command name is derived from fn_name: `get_processor` →
        // `get-processor`, variant `GetProcessor`, args struct
        // `ProcessorsGetProcessorArgs`.
        assert!(
            src.contains("ProcessorsGetProcessorArgs"),
            "missing ProcessorsGetProcessorArgs struct"
        );
        assert!(
            src.contains("ProcessorsDeleteProcessorArgs"),
            "missing ProcessorsDeleteProcessorArgs struct"
        );
        assert!(
            src.contains("name = \"get-processor\""),
            "missing get-processor command name"
        );
        assert!(
            src.contains("name = \"delete-processor\""),
            "missing delete-processor command name"
        );
    }

    #[test]
    fn emit_produces_dry_run_branch_for_put() {
        let ep_put = make_endpoint(
            HttpMethod::Put,
            "update_processor",
            "/processors/{id}",
            vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            Some("ProcessorEntity"),
        );
        let spec = make_spec(vec![make_tag("Processors", vec![ep_put])]);
        let files = emit(spec);
        let src = &files[0].1;

        assert!(
            src.contains("if ctx.dry_run"),
            "mutating handler should emit dry-run branch"
        );
        assert!(
            src.contains("crate::dry_run::print"),
            "dry-run branch should call crate::dry_run::print"
        );
        assert!(
            src.contains("crate::dry_run::CliCtx"),
            "handler signature should take CliCtx"
        );
    }

    /// The source of the handler for a single endpoint tagged `Flow`.
    fn handler_source(ep: Endpoint) -> String {
        let spec = make_spec(vec![make_tag("Flow", vec![ep])]);
        let files = emit(spec);
        let src = &files[0].1;
        let start = src.find("async fn handle_flow_").expect("handler missing");
        src[start..].to_string()
    }

    #[test]
    fn get_has_a_dry_run_branch_before_the_call() {
        let src = handler_source(make_endpoint(
            HttpMethod::Get,
            "get_about",
            "/flow/about",
            vec![],
            Some("AboutEntity"),
        ));
        let dry_run = src.find("if ctx.dry_run").expect("no dry-run branch");
        let call = src.find(".get_about(").expect("no call");
        assert!(dry_run < call, "{src}");
    }

    #[test]
    fn every_response_kind_reaches_the_output() {
        let json = ResponseBodyKind::Json {
            schema_ref: "serde_json::Value".to_string(),
        };
        for (kind, expected) in [
            (json, "CliOutput::from_entity("),
            (ResponseBodyKind::Text, "CliOutput::Text("),
            (ResponseBodyKind::Xml, "CliOutput::Text("),
            (ResponseBodyKind::OctetStream, "CliOutput::Bytes("),
            (ResponseBodyKind::Wildcard, "CliOutput::Bytes("),
        ] {
            // Only responses with a named schema have a `response_type`.
            let mut ep = make_endpoint(HttpMethod::Get, "get_it", "/flow/it", vec![], None);
            ep.response_kind = kind.clone();
            let src = handler_source(ep);
            assert!(src.contains(expected), "{kind:?}: {src}");
        }
    }

    #[test]
    fn dry_run_path_encoding_depends_on_the_param() {
        for (multi_segment, expected) in
            [(false, "encode_segment("), (true, "encode_multi_segment(")]
        {
            let param = PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment,
            };
            let src = handler_source(make_endpoint(
                HttpMethod::Get,
                "get_it",
                "/flow/{id}",
                vec![param],
                None,
            ));
            assert!(src.contains(expected), "{src}");
        }
    }

    #[test]
    fn emit_produces_confirm_branch_for_delete() {
        let ep_delete = make_endpoint(
            HttpMethod::Delete,
            "delete_processor",
            "/processors/{id}",
            vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            None,
        );
        let spec = make_spec(vec![make_tag("Processors", vec![ep_delete])]);
        let files = emit(spec);
        let src = &files[0].1;

        assert!(
            src.contains("crate::confirm::confirm_destructive"),
            "DELETE handler should emit confirm branch"
        );
    }

    #[test]
    fn emit_does_not_emit_confirm_branch_for_put() {
        let ep_put = make_endpoint(
            HttpMethod::Put,
            "update_processor",
            "/processors/{id}",
            vec![PathParam {
                name: "id".to_string(),
                doc: None,
                multi_segment: false,
            }],
            Some("ProcessorEntity"),
        );
        let spec = make_spec(vec![make_tag("Processors", vec![ep_put])]);
        let files = emit(spec);
        let src = &files[0].1;

        let put_start = src
            .find("async fn handle_processors_update_processor")
            .expect("PUT handler missing");
        let rest = &src[put_start..];
        let next_fn = rest[1..]
            .find("\nasync fn ")
            .map(|i| i + 1)
            .unwrap_or(rest.len());
        let handler_body = &rest[..next_fn];
        assert!(
            !handler_body.contains("confirm_destructive"),
            "PUT handler must not emit confirm branch"
        );
    }
}
