//! Emits the client for one spec, for tests that do not depend on versions.

use nifi_openapi_gen::canonical::canonicalize;
use nifi_openapi_gen::emit::client::emit_client;
use nifi_openapi_gen::non_additive_overrides::NonAdditiveOverrides;
use nifi_openapi_gen::parser::ApiSpec;

/// The files in `dir`, which is `api` or `types`, as name and content.
pub fn emit_dir(spec: &ApiSpec, dir: &str) -> Vec<(String, String)> {
    let canonical = canonicalize(&[("2.6.0".to_string(), spec.clone())]);
    emit_client(&canonical, &NonAdditiveOverrides::empty())
        .into_iter()
        .filter_map(|(path, content)| {
            let name = path.strip_prefix(dir).ok()?.to_str()?.to_string();
            Some((name, content))
        })
        .collect()
}
