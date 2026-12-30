//! Emits `api/*.rs`: one struct per API tag that borrows the client and has a
//! method per endpoint.

use std::collections::BTreeMap;

use crate::emit::method::{self, ClientMethodCtx, EmitMode};
use crate::parser::TagGroup;

use super::index::{IndexedEndpoint, VersionIndex};

pub(super) fn emit_api(index: &VersionIndex<'_>) -> Vec<(String, String)> {
    let mut by_tag: BTreeMap<&str, Vec<&IndexedEndpoint<'_>>> = BTreeMap::new();
    for endpoint in &index.endpoints {
        by_tag.entry(endpoint.tag).or_default().push(endpoint);
    }

    let mut modules = String::new();
    let mut accessors = String::from("impl crate::NifiClient {\n");
    let mut files = Vec::new();
    for (tag, endpoints) in &by_tag {
        let names = newest_tag(index, tag);
        let since = endpoints
            .iter()
            .map(|e| index.since(&e.ranges))
            .min()
            .expect("a tag has endpoints");
        let gate = index.gate(since);
        let (module, accessor, name) = (&names.module_name, &names.accessor_fn, &names.struct_name);
        modules.push_str(&format!("{gate}pub mod {module};\n"));
        accessors.push_str(&format!(
            "/// The [{tag} API](https://nifi.apache.org/nifi-docs/rest-api.html).\n\
             {gate}pub fn {accessor}(&self) -> {module}::{name}<'_> {{ {module}::{name} {{ client: self }} }}\n"
        ));
        files.push((
            format!("{module}.rs"),
            crate::util::format_source(&emit_tag(index, names, endpoints)),
        ));
    }
    accessors.push_str("}\n");
    files.push((
        "mod.rs".to_string(),
        crate::util::format_source(&format!("{modules}\n{accessors}")),
    ));
    files
}

/// Names of a tag, taken from the newest version that has it.
fn newest_tag<'a>(index: &VersionIndex<'a>, tag: &str) -> &'a TagGroup {
    index
        .specs
        .iter()
        .rev()
        .find_map(|spec| spec.tags.iter().find(|t| t.tag == tag))
        .expect("the tag of an endpoint is in a spec")
}

fn emit_tag(
    index: &VersionIndex<'_>,
    tag: &TagGroup,
    endpoints: &[&IndexedEndpoint<'_>],
) -> String {
    let name = &tag.struct_name;
    check_method_names(&tag.tag, endpoints);
    let mut out = format!(
        "use crate::{{NifiClient, NifiError}};\n\n\
         /// Methods of the {} API.\n\
         pub struct {name}<'a> {{\n    pub(crate) client: &'a NifiClient,\n}}\n\n\
         #[allow(clippy::too_many_arguments, clippy::vec_init_then_push)]\n\
         impl {name}<'_> {{\n",
        tag.tag
    );
    for indexed in endpoints {
        let endpoint = &indexed.endpoint;
        let ctx = ClientMethodCtx {
            endpoint: format!("{} {}", endpoint.method.as_str(), endpoint.path),
            gate: index.gate(index.since(&indexed.ranges)),
            ranges: (!indexed.ranges.is_always(&index.versions)).then_some(&indexed.ranges),
            query_param_ranges: &indexed.query_param_ranges,
        };
        method::emit_method(endpoint, &EmitMode::Client(ctx), &mut out);
    }
    out.push_str("}\n");
    out
}

/// Panics if two endpoints of a tag have the same method name. The parser has
/// checked this within each version. Here they come from different ones.
fn check_method_names(tag: &str, endpoints: &[&IndexedEndpoint<'_>]) {
    let mut paths: BTreeMap<&str, String> = BTreeMap::new();
    for indexed in endpoints {
        let ep = &indexed.endpoint;
        let call = format!("{} {}", ep.method.as_str(), ep.path);
        if let Some(other) = paths.insert(&ep.fn_name, call.clone()) {
            panic!(
                "nifi-openapi-gen: `{other}` and `{call}` in tag {tag} exist in different NiFi \
                 versions and would both become the method `{}`. Give one of them another name \
                 in NAMING_OVERRIDES in naming_overrides.rs.",
                ep.fn_name
            );
        }
    }
}
