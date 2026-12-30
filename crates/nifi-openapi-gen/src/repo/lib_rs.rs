use crate::layout::RepoLayout;
use crate::plan::FileEdit;
use crate::util::version_to_feature;

/// Returns a `FileEdit::ReplaceBlock` for the feature flags doc table in `lib.rs`.
pub fn emit_lib_rs_feature_flags(layout: &RepoLayout, versions: &[&str]) -> Vec<FileEdit> {
    let features: Vec<String> = versions
        .iter()
        .map(|v| format!("`{}`", version_to_feature(v)))
        .collect();
    let features_list = features.join(", ");
    // No trailing newline here: `replace_between_markers` adds one, which puts
    // the end marker directly on the line after the table row.
    let content = format!(
        "//! | {features_list} | Compile against one NiFi version. The latest version is the default. |"
    );
    vec![FileEdit::ReplaceBlock {
        path: layout.client_lib_rs.clone(),
        start_marker: "<!-- NIFI_FEATURE_FLAGS_START -->".into(),
        end_marker: "<!-- NIFI_FEATURE_FLAGS_END -->".into(),
        content,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::RepoLayout;
    use crate::plan::FileEdit;
    use std::path::Path;

    #[test]
    fn emit_lib_rs_feature_flags_returns_replace_block() {
        let layout = RepoLayout::from_workspace_root(Path::new("/fake"));
        let edits = emit_lib_rs_feature_flags(&layout, &["2.7.2", "2.8.0"]);
        assert_eq!(edits.len(), 1);
        assert!(
            matches!(&edits[0], FileEdit::ReplaceBlock { path, start_marker, content, .. }
                if *path == Path::new("/fake/crates/nifi-rust-client/src/lib.rs")
                && start_marker.contains("NIFI_FEATURE_FLAGS_START")
                && content.contains("nifi-2-7-2")
                && content.contains("nifi-2-8-0")
            )
        );
    }
}
