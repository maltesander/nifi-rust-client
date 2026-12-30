//! In which NiFi versions an endpoint, parameter, field or type exists.
//!
//! A range is a run of neighbouring supported versions. Most items have one
//! range that is still open. An item that NiFi removed has a closed range, and
//! one that came back later has several.

use crate::canonical::VersionSet;
use crate::util::version_to_feature;

/// One run of versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    /// First version that has the item.
    pub since: String,
    /// First version that no longer has it. `None` if the newest one still does.
    pub removed_in: Option<String>,
}

/// All ranges of an item, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRanges(pub Vec<Range>);

impl VersionRanges {
    /// `all_versions` are the supported versions in semver order.
    pub fn new(set: &VersionSet, all_versions: &[String]) -> Self {
        let mut ranges: Vec<Range> = Vec::new();
        for version in all_versions {
            let open = ranges.last_mut().filter(|r| r.removed_in.is_none());
            match (open, set.contains(version)) {
                (None, true) => ranges.push(Range {
                    since: version.clone(),
                    removed_in: None,
                }),
                (Some(range), false) => range.removed_in = Some(version.clone()),
                (Some(_), true) | (None, false) => {}
            }
        }
        Self(ranges)
    }

    /// Whether every supported version has the item.
    pub fn is_always(&self, all_versions: &[String]) -> bool {
        matches!(self.0.as_slice(), [only] if only.removed_in.is_none())
            && self.starts_with_oldest(all_versions)
    }

    /// The Cargo feature that makes the item available. `None` if the oldest
    /// supported version has it.
    pub fn feature(&self, all_versions: &[String]) -> Option<String> {
        let first = self.0.first()?;
        (!self.starts_with_oldest(all_versions)).then(|| version_to_feature(&first.since))
    }

    /// One line of documentation. `None` if every supported version has the item.
    pub fn doc(&self, all_versions: &[String], replaced_by: Option<&str>) -> Option<String> {
        if self.is_always(all_versions) {
            return None;
        }
        let mut sentences = Vec::new();
        for (i, range) in self.0.iter().enumerate() {
            let removed_in = range.removed_in.as_deref();
            let since = &range.since;
            sentences.push(match (i, removed_in) {
                (0, Some(removed)) if self.starts_with_oldest(all_versions) => {
                    format!("Removed in NiFi {removed}.")
                }
                (0, None) => format!("Since NiFi {since}."),
                (0, Some(removed)) => format!("Since NiFi {since}, removed in {removed}."),
                (_, None) => format!("Again since {since}."),
                (_, Some(removed)) => format!("Again since {since}, removed in {removed}."),
            });
        }
        if let Some(replacement) = replaced_by {
            sentences.push(format!("Replaced by `{replacement}`."));
        }
        Some(sentences.join(" "))
    }

    fn starts_with_oldest(&self, all_versions: &[String]) -> bool {
        self.0.first().map(|r| &r.since) == all_versions.first()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<String> {
        ["2.6.0", "2.9.0", "2.10.0", "2.13.0"]
            .map(String::from)
            .to_vec()
    }

    fn ranges(versions: &[&str]) -> VersionRanges {
        let mut set = VersionSet::new();
        for version in versions {
            set.insert(version);
        }
        VersionRanges::new(&set, &all())
    }

    fn range(since: &str, removed_in: Option<&str>) -> Range {
        Range {
            since: since.to_string(),
            removed_in: removed_in.map(String::from),
        }
    }

    #[test]
    fn every_version() {
        let r = ranges(&["2.6.0", "2.9.0", "2.10.0", "2.13.0"]);
        assert_eq!(r.0, [range("2.6.0", None)]);
        assert!(r.is_always(&all()));
        assert_eq!(r.feature(&all()), None);
        assert_eq!(r.doc(&all(), None), None);
    }

    #[test]
    fn added_later() {
        let r = ranges(&["2.10.0", "2.13.0"]);
        assert_eq!(r.0, [range("2.10.0", None)]);
        assert!(!r.is_always(&all()));
        assert_eq!(r.feature(&all()).as_deref(), Some("nifi-2-10-0"));
        assert_eq!(r.doc(&all(), None).as_deref(), Some("Since NiFi 2.10.0."));
    }

    #[test]
    fn removed() {
        let r = ranges(&["2.6.0", "2.9.0"]);
        assert_eq!(r.0, [range("2.6.0", Some("2.10.0"))]);
        assert!(!r.is_always(&all()));
        assert_eq!(r.feature(&all()), None);
        assert_eq!(
            r.doc(&all(), None).as_deref(),
            Some("Removed in NiFi 2.10.0.")
        );
    }

    #[test]
    fn renamed() {
        assert_eq!(
            ranges(&["2.6.0", "2.9.0"])
                .doc(&all(), Some("get_new"))
                .as_deref(),
            Some("Removed in NiFi 2.10.0. Replaced by `get_new`.")
        );
    }

    #[test]
    fn added_and_removed() {
        assert_eq!(
            ranges(&["2.9.0"]).doc(&all(), None).as_deref(),
            Some("Since NiFi 2.9.0, removed in 2.10.0.")
        );
    }

    #[test]
    fn came_back() {
        let r = ranges(&["2.9.0", "2.13.0"]);
        assert_eq!(r.0, [range("2.9.0", Some("2.10.0")), range("2.13.0", None)]);
        assert_eq!(r.feature(&all()).as_deref(), Some("nifi-2-9-0"));
        assert_eq!(
            r.doc(&all(), None).as_deref(),
            Some("Since NiFi 2.9.0, removed in 2.10.0. Again since 2.13.0.")
        );
    }

    #[test]
    fn came_back_after_being_there_from_the_start() {
        assert_eq!(
            ranges(&["2.6.0", "2.13.0"]).doc(&all(), None).as_deref(),
            Some("Removed in NiFi 2.9.0. Again since 2.13.0.")
        );
    }
}
