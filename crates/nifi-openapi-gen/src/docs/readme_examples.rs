use crate::layout::RepoLayout;
use crate::plan::FileEdit;
use crate::util::version_to_feature;

/// The dependency lines shown in the README and in the docs of `lib.rs`.
/// `pinned` is the version whose feature the second example enables.
fn dependency_example(pinned: &str, crate_version: &str) -> String {
    let feature = version_to_feature(pinned);
    format!(
        "```toml\n\
         [dependencies]\n\
         nifi-rust-client = \"{crate_version}\"\n\
         \n\
         # Or only the API that NiFi {pinned} has:\n\
         nifi-rust-client = {{ version = \"{crate_version}\", default-features = false, features = [\"{feature}\"] }}\n\
         ```"
    )
}

/// Returns a `ReplaceBlock` edit for the dependency example in the docs of `lib.rs`.
pub fn emit_lib_rs_examples(
    layout: &RepoLayout,
    pinned: &str,
    crate_version: &str,
) -> Vec<FileEdit> {
    let content = dependency_example(pinned, crate_version)
        .lines()
        .map(|line| format!("//! {line}").trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    vec![FileEdit::ReplaceBlock {
        path: layout.client_lib_rs.clone(),
        start_marker: "<!-- DEPENDENCY_EXAMPLE_START -->".into(),
        end_marker: "<!-- DEPENDENCY_EXAMPLE_END -->".into(),
        content,
    }]
}

/// Returns a `ReplaceBlock` edit for the dependency example in the client README.
pub fn emit_client_readme_examples(
    layout: &RepoLayout,
    pinned: &str,
    crate_version: &str,
) -> Vec<FileEdit> {
    vec![FileEdit::ReplaceBlock {
        path: layout.client_readme.clone(),
        start_marker: "<!-- DEPENDENCY_EXAMPLE_START -->".into(),
        end_marker: "<!-- DEPENDENCY_EXAMPLE_END -->".into(),
        content: dependency_example(pinned, crate_version),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn examples_show_the_default_and_a_pinned_version() {
        let layout = RepoLayout::from_workspace_root(Path::new("/fake"));
        let edits = [
            emit_client_readme_examples(&layout, "2.9.0", "0.19"),
            emit_lib_rs_examples(&layout, "2.9.0", "0.19"),
        ]
        .concat();
        let paths = ["README.md", "src/lib.rs"];
        assert_eq!(edits.len(), paths.len());
        for (edit, expected) in edits.iter().zip(paths) {
            let FileEdit::ReplaceBlock { path, content, .. } = edit else {
                panic!("expected ReplaceBlock");
            };
            assert!(path.ends_with(expected));
            assert!(content.contains("nifi-rust-client = \"0.19\""));
            assert!(content.contains("features = [\"nifi-2-9-0\"]"));
        }
    }
}
