//! Load the bundled specs of several NiFi versions.

use std::path::Path;

use crate::parser::ApiSpec;

/// Load the spec of each version from `specs_dir`, apply the naming overrides and
/// run the naming checks. Panics if a spec is missing or a check fails.
pub fn load_specs(specs_dir: &Path, versions: &[String]) -> Vec<(String, ApiSpec)> {
    let mut specs: Vec<(String, ApiSpec)> = versions
        .iter()
        .map(|version| {
            let path = specs_dir.join(version).join("nifi-api.json");
            assert!(path.exists(), "Spec not found: {}", path.display());
            let spec = crate::parser::load(path.to_str().expect("UTF-8 spec path"));
            (version.clone(), spec)
        })
        .collect();

    for (version, spec) in &mut specs {
        crate::naming::apply_overrides_and_check_single(spec, version);
    }
    crate::naming::check_drift(&specs);
    specs
}
