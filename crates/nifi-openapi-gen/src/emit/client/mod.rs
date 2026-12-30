//! Emits the API methods and types of the client: one set that covers every
//! bundled NiFi version.
//!
//! API that the oldest version does not have is gated by the feature of the
//! version that added it. Everything else that differs between the versions is
//! checked when a method is called, because features may only ever add API.

pub(crate) mod api;
pub(crate) mod index;
mod types;

use std::path::PathBuf;

use crate::canonical::CanonicalSpec;
use crate::non_additive_overrides::NonAdditiveOverrides;

use index::VersionIndex;

/// Emit all files, as paths relative to `$OUT_DIR` and their contents.
pub fn emit_client(
    canonical: &CanonicalSpec,
    overrides: &NonAdditiveOverrides,
) -> Vec<(PathBuf, String)> {
    let index = VersionIndex::new(canonical, overrides);
    let in_dir =
        |dir: &'static str| move |(name, content)| (PathBuf::from(dir).join(name), content);

    let mut files: Vec<(PathBuf, String)> = Vec::new();
    files.extend(api::emit_api(&index).into_iter().map(in_dir("api")));
    files.extend(types::emit_types(&index).into_iter().map(in_dir("types")));
    files.push((PathBuf::from("newest.rs"), emit_newest(&index)));
    files
}

/// The newest NiFi version that the client knows.
fn emit_newest(index: &VersionIndex<'_>) -> String {
    let newest = index.versions.last().expect("at least one spec");
    format!(
        "pub(crate) const NEWEST_KNOWN: (u64, u64) = {};\n",
        major_minor(newest)
    )
}

/// A version as the tuple the client compares, for example `(2, 9)`.
pub(crate) fn major_minor(version: &str) -> String {
    let version = semver::Version::parse(version).expect("spec directories are versions");
    format!("({}, {})", version.major, version.minor)
}
