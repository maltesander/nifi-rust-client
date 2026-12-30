//! Stable public API for `build.rs` callers.
//!
//! This module is the **only** part of `nifi-openapi-gen` covered by a
//! stability guarantee. Downstream `build.rs` scripts should depend on:
//!
//! - [`GenerateConfig`] and [`GenerateConfig::from_specs_dir`]
//! - [`generate_client`]
//! - [`generate_cli`]
//! - [`generate_integration_tests`]
//! - The top-level [`crate::specs_dir`] helper
//! - The generated file layout written under the caller-supplied `out_dir`:
//!   - `generated_lib.rs`: the entry point to `include!()` from `lib.rs`
//!   - `api/*.rs`, `types/*.rs` and `newest.rs`: the client for all versions
//!   - `generated_cli.rs`: the CLI commands, written by [`generate_cli`]
//!
//! All other modules in `nifi-openapi-gen` (`parser`, `emit`, `diff`,
//! `docs`, `repo`, `util`) are implementation details. They remain `pub`
//! so the generator's own integration tests can reach them, but they are
//! marked `#[doc(hidden)]` and are **not** covered by semver. Breaking
//! changes to those modules will not trigger a major version bump.
//!
//! The contract above is guaranteed stable within a `0.x` minor-version
//! range and will be reconsidered for `1.0`.

use std::path::Path;

use crate::spec_set::load_specs;
use crate::util::sort_versions_semver;

// ── Configuration ───────────────────────────────────────────────────────────

/// The NiFi versions to generate CLI commands and integration tests for.
pub struct GenerateConfig {
    /// NiFi versions in semver order, oldest first, e.g. `["2.6.0", "2.7.2"]`.
    pub versions: Vec<String>,
}

impl GenerateConfig {
    /// All versions that have a spec in `specs_dir`.
    pub fn from_specs_dir(specs_dir: &Path) -> Self {
        let mut versions = crate::util::discover_spec_versions(specs_dir);
        sort_versions_semver(&mut versions);
        Self { versions }
    }
}

// ── Code generation ─────────────────────────────────────────────────────────

/// Generate the API methods and types of the client into `out_dir`.
///
/// The output covers every version in `specs_dir` and does not depend on Cargo
/// features. The caller should `include!` the generated `generated_lib.rs` from
/// its `lib.rs`.
pub fn generate_client(specs_dir: &Path, out_dir: &Path) {
    let versions = GenerateConfig::from_specs_dir(specs_dir).versions;
    let canonical = crate::canonical::canonicalize(&load_specs(specs_dir, &versions));
    let overrides = crate::non_additive_overrides::NonAdditiveOverrides::approved();
    for (path, content) in crate::emit::client::emit_client(&canonical, &overrides) {
        write_generated(&out_dir.join(path), &with_header(&content));
    }
    write_generated(&out_dir.join("generated_lib.rs"), &lib_rs_fragment(out_dir));
}

/// Generate integration tests for the differences between the versions into
/// `out_dir`.
///
/// The files are meant for `include!`. The including file must provide
/// `mod helpers;`. Produces no output for fewer than two versions.
pub fn generate_integration_tests(specs_dir: &Path, out_dir: &Path, config: &GenerateConfig) {
    if config.versions.len() < 2 {
        return;
    }

    let all_parsed = load_specs(specs_dir, &config.versions);

    let diffs = crate::diff_consecutive(&all_parsed);

    let (enum_tests, _) = crate::emit_enum_coverage_tests(&all_parsed, &diffs);
    let (endpoint_tests, _) = crate::emit_endpoint_availability_tests(&all_parsed, &diffs);
    let field_tests = crate::emit_field_presence_tests(&all_parsed, &diffs);
    let (param_tests, _) = crate::emit_query_param_coverage_tests(&all_parsed, &diffs);

    for (filename, content) in [
        ("enum_coverage.rs", enum_tests),
        ("endpoint_availability.rs", endpoint_tests),
        ("field_presence.rs", field_tests),
        ("query_param_coverage.rs", param_tests),
    ] {
        write_generated(&out_dir.join(filename), &with_header(&content));
    }
}

/// Generate CLI subcommand code (clap derive structs + handlers).
///
/// The commands cover every configured version, like the methods of the client.
/// Writes `generated_cli.rs` into `out_dir`.
pub fn generate_cli(specs_dir: &Path, out_dir: &Path, config: &GenerateConfig) {
    let canonical = crate::canonical::canonicalize(&load_specs(specs_dir, &config.versions));
    let overrides = crate::non_additive_overrides::NonAdditiveOverrides::approved();
    let files = crate::emit::cli::emit_cli(&canonical, &overrides);
    for (filename, content) in files {
        write_generated(&out_dir.join(&filename), &with_header(&content));
    }
}

// ── Private helpers ─────────────────────────────────────────────────────────

/// The content of `generated_lib.rs`, which declares the generated modules.
///
/// It uses `#[path]` with absolute paths, because `env!("OUT_DIR")` is not allowed
/// there.
fn lib_rs_fragment(out_dir: &Path) -> String {
    // On Windows a path has backslashes, which would be read as escape sequences
    // in the string literal. `#[path]` accepts forward slashes everywhere.
    let out_dir = out_dir.display().to_string().replace('\\', "/");
    [
        ("api", "The API methods, one module per group of endpoints."),
        ("types", "The types that the API methods send and receive."),
    ]
    .map(|(module, doc)| {
        format!(
            "/// {doc}\n#[path = \"{out_dir}/{module}/mod.rs\"]\n#[allow(missing_docs)]\npub mod {module};\n"
        )
    })
    .join("\n")
}

/// Write `content` to `path`, creating parent directories as needed.
fn write_generated(path: &Path, content: &str) {
    // Normalize to exactly one trailing newline.
    let normalized = format!("{}\n", content.trim_end());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| {
            panic!("failed to create directory {}: {e}", parent.display());
        });
    }
    std::fs::write(path, &normalized).unwrap_or_else(|e| {
        panic!("failed to write {}: {e}", path.display());
    });
}

/// Prepend the `@generated` header.
fn with_header(content: &str) -> String {
    format!("// @generated by nifi-openapi-gen from build.rs. Do not edit.\n\n{content}")
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lib_rs_fragment_declares_the_modules() {
        let fragment = lib_rs_fragment(Path::new("/tmp/out"));
        assert!(fragment.contains("#[path = \"/tmp/out/api/mod.rs\"]"));
        assert!(fragment.contains("pub mod api;"));
        assert!(fragment.contains("pub mod types;"));
    }

    /// Backslashes in a string literal are escape sequences, and rustc rejects
    /// unknown ones such as `\a`.
    #[test]
    fn lib_rs_fragment_normalizes_windows_separators() {
        let fragment = lib_rs_fragment(Path::new(r"D:\a\nifi-lens\target\out"));
        assert!(!fragment.contains('\\'), "{fragment}");
        assert!(fragment.contains("#[path = \"D:/a/nifi-lens/target/out/types/mod.rs\"]"));
    }

    #[test]
    fn write_generated_creates_parent_dirs() {
        let tmp = std::env::temp_dir().join("nifi_build_api_test_write");
        let _ = std::fs::remove_dir_all(&tmp);
        let path = tmp.join("a").join("b").join("test.rs");

        write_generated(&path, "fn main() {}");

        assert!(path.exists());
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(content, "fn main() {}\n");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
