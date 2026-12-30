use crate::layout::RepoLayout;
use crate::plan::FileEdit;
use crate::util::version_to_feature;

/// Set the version features in the client crate's `Cargo.toml`. Each one enables
/// the one before it, and `default` is the newest. `versions` are oldest first.
pub fn patch_client_cargo_features(toml_str: &str, versions: &[&str]) -> String {
    let mut doc = toml_str
        .parse::<toml_edit::DocumentMut>()
        .expect("valid Cargo.toml");

    if !doc.contains_key("features") {
        doc["features"] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    let features = doc["features"]
        .as_table_mut()
        .expect("[features] is a table");

    let list = |items: Option<String>| toml_edit::value(items.iter().collect::<toml_edit::Array>());
    let mut previous = None;
    for version in versions {
        let feature = version_to_feature(version);
        features.insert(&feature, list(previous.replace(feature.clone())));
    }
    features.insert("default", list(previous));

    features.sort_values();
    doc.to_string()
}

/// Returns a `FileEdit::Overwrite` for the client crate's Cargo.toml.
pub fn emit_cargo_features_client(
    layout: &RepoLayout,
    current_toml: &str,
    versions: &[&str],
) -> Vec<FileEdit> {
    let patched = patch_client_cargo_features(current_toml, versions);
    vec![FileEdit::Overwrite {
        path: layout.client_cargo_toml.clone(),
        content: patched,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::RepoLayout;
    use crate::plan::FileEdit;
    use std::path::Path;

    #[test]
    fn emit_cargo_features_client_returns_overwrite() {
        let layout = RepoLayout::from_workspace_root(Path::new("/fake"));
        let toml = "[package]\nname = \"nifi-rust-client\"\n";
        let edits = super::emit_cargo_features_client(&layout, toml, &["2.8.0"]);
        assert_eq!(edits.len(), 1);
        assert!(matches!(&edits[0], FileEdit::Overwrite { path, content }
            if *path == Path::new("/fake/crates/nifi-rust-client/Cargo.toml")
            && content.contains("nifi-2-8-0")
        ));
    }

    #[test]
    fn test_patch_client_cargo_features_adds_section() {
        let toml = "[package]\nname = \"nifi-rust-client\"\n";
        let result = patch_client_cargo_features(toml, &["2.8.0"]);
        assert!(result.contains("[features]"));
        assert!(result.contains("default = [\"nifi-2-8-0\"]"));
        assert!(result.contains("nifi-2-8-0 = []"));
    }

    #[test]
    fn test_patch_client_cargo_features_idempotent() {
        let toml = "[package]\nname = \"nifi-rust-client\"\n\n[features]\ndefault = [\"nifi-2-8-0\"]\nnifi-2-8-0 = []\n";
        let result = patch_client_cargo_features(toml, &["2.8.0"]);
        assert_eq!(result.matches("nifi-2-8-0 = []").count(), 1);
    }

    #[test]
    fn each_version_enables_the_previous_one() {
        let toml = "[package]\nname = \"nifi-rust-client\"\n";
        let result = patch_client_cargo_features(toml, &["2.6.0", "2.9.0", "2.10.0"]);
        for line in [
            "default = [\"nifi-2-10-0\"]",
            "nifi-2-10-0 = [\"nifi-2-9-0\"]",
            "nifi-2-9-0 = [\"nifi-2-6-0\"]",
            "nifi-2-6-0 = []",
        ] {
            assert!(result.contains(line), "missing {line} in:\n{result}");
        }
    }

    #[test]
    fn adding_a_version_extends_the_chain() {
        let old = patch_client_cargo_features("[features]\n", &["2.6.0", "2.9.0"]);
        let result = patch_client_cargo_features(&old, &["2.6.0", "2.9.0", "2.10.0"]);
        assert!(result.contains("default = [\"nifi-2-10-0\"]"), "{result}");
        assert!(
            result.contains("nifi-2-10-0 = [\"nifi-2-9-0\"]"),
            "{result}"
        );
        assert_eq!(result.matches("nifi-2-9-0 = ").count(), 1, "{result}");
    }
}
