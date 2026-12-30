use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A single file mutation the generator wants to make.
#[derive(Debug, Clone)]
pub enum FileEdit {
    /// Replace content between a marker pair.
    ReplaceBlock {
        path: PathBuf,
        start_marker: String,
        end_marker: String,
        content: String,
    },
    /// Overwrite the entire file.
    Overwrite { path: PathBuf, content: String },
    /// Create the file from a template if missing, then replace a marker block.
    CreateOrReplaceBlock {
        path: PathBuf,
        start_marker: String,
        end_marker: String,
        content: String,
        template: String,
    },
}

impl FileEdit {
    pub fn path(&self) -> &Path {
        match self {
            Self::ReplaceBlock { path, .. }
            | Self::Overwrite { path, .. }
            | Self::CreateOrReplaceBlock { path, .. } => path,
        }
    }

    /// The part of the file this edit writes. No two edits may share one.
    fn target(&self) -> &str {
        match self {
            Self::Overwrite { .. } => "(full overwrite)",
            Self::ReplaceBlock { start_marker, .. }
            | Self::CreateOrReplaceBlock { start_marker, .. } => start_marker,
        }
    }

    /// Compute the file content after this edit, without writing it.
    fn render(&self) -> Result<Rendered, Vec<PlanError>> {
        let path = self.path();
        let on_disk = match std::fs::read_to_string(path) {
            Ok(content) => Some(content),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(source) => return Err(vec![io_error(path, source)]),
        };
        let planned = match self {
            Self::Overwrite { content, .. } => {
                if on_disk.is_none() {
                    return Err(vec![file_not_found(path)]);
                }
                content.clone()
            }
            Self::ReplaceBlock {
                start_marker,
                end_marker,
                content,
                ..
            } => {
                let Some(base) = &on_disk else {
                    return Err(vec![file_not_found(path)]);
                };
                replace_block(path, base, start_marker, end_marker, content)?
            }
            Self::CreateOrReplaceBlock {
                start_marker,
                end_marker,
                content,
                template,
                ..
            } => {
                let base = on_disk.as_ref().unwrap_or(template);
                replace_block(path, base, start_marker, end_marker, content)?
            }
        };
        Ok(Rendered { on_disk, planned })
    }
}

/// A file before and after an edit. `on_disk` is `None` if the file is missing.
struct Rendered {
    on_disk: Option<String>,
    planned: String,
}

impl Rendered {
    fn is_up_to_date(&self) -> bool {
        self.on_disk.as_ref() == Some(&self.planned)
    }
}

fn file_not_found(path: &Path) -> PlanError {
    PlanError::FileNotFound {
        path: path.to_path_buf(),
    }
}

fn io_error(path: &Path, source: std::io::Error) -> PlanError {
    PlanError::IoError {
        path: path.to_path_buf(),
        source,
    }
}

fn replace_block(
    path: &Path,
    base: &str,
    start_marker: &str,
    end_marker: &str,
    content: &str,
) -> Result<String, Vec<PlanError>> {
    let missing: Vec<PlanError> = [start_marker, end_marker]
        .into_iter()
        .filter(|marker| !base.contains(marker))
        .map(|marker| PlanError::MarkerNotFound {
            path: path.to_path_buf(),
            marker: marker.to_string(),
        })
        .collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    Ok(crate::util::replace_between_markers(
        base,
        start_marker,
        end_marker,
        content,
    ))
}

#[derive(Debug)]
pub enum PlanError {
    FileNotFound {
        path: PathBuf,
    },
    MarkerNotFound {
        path: PathBuf,
        marker: String,
    },
    DuplicateTarget {
        path: PathBuf,
        marker: String,
    },
    IoError {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FileNotFound { path } => write!(f, "file not found: {}", path.display()),
            Self::MarkerNotFound { path, marker } => {
                write!(f, "marker '{}' not found in {}", marker, path.display())
            }
            Self::DuplicateTarget { path, marker } => {
                write!(
                    f,
                    "duplicate write to marker '{}' in {}",
                    marker,
                    path.display()
                )
            }
            Self::IoError { path, source } => {
                write!(f, "I/O error on {}: {}", path.display(), source)
            }
        }
    }
}

impl std::error::Error for PlanError {}

/// Summary of what `apply()` did.
#[derive(Debug, Default)]
pub struct ApplyReport {
    pub written: usize,
    pub unchanged: usize,
}

/// One file that drifted from the plan.
#[derive(Debug)]
pub struct DriftEntry {
    pub path: PathBuf,
    pub diff_lines: Vec<String>,
}

/// Summary of what `check()` found.
#[derive(Debug)]
pub struct CheckReport {
    pub drifted: Vec<DriftEntry>,
    pub up_to_date: usize,
}

impl CheckReport {
    pub fn has_drift(&self) -> bool {
        !self.drifted.is_empty()
    }
}

impl std::fmt::Display for CheckReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const TRUNCATE_AT: usize = 5;

        for entry in &self.drifted {
            writeln!(f, "DRIFT {}", entry.path.display())?;
            let total = entry.diff_lines.len();
            let show = if f.alternate() {
                total
            } else {
                total.min(TRUNCATE_AT)
            };
            for line in &entry.diff_lines[..show] {
                writeln!(f, "  {line}")?;
            }
            if !f.alternate() && total > TRUNCATE_AT {
                writeln!(
                    f,
                    "  ... ({} more lines, use --verbose for full diff)",
                    total - TRUNCATE_AT
                )?;
            }
        }
        writeln!(
            f,
            "\n{} file(s) drifted, {} up to date",
            self.drifted.len(),
            self.up_to_date
        )
    }
}

/// Produce a minimal line-level diff.
fn simple_diff(old: &str, new: &str) -> Vec<String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut diff = Vec::new();

    let max_len = old_lines.len().max(new_lines.len());
    for i in 0..max_len {
        let old_line = old_lines.get(i).copied();
        let new_line = new_lines.get(i).copied();
        match (old_line, new_line) {
            (Some(o), Some(n)) if o != n => {
                diff.push(format!("-{o}"));
                diff.push(format!("+{n}"));
            }
            (Some(o), None) => {
                diff.push(format!("-{o}"));
            }
            (None, Some(n)) => {
                diff.push(format!("+{n}"));
            }
            _ => {}
        }
    }
    diff
}

/// Collects all `FileEdit`s and validates/applies them.
pub struct MutationPlan {
    pub edits: Vec<FileEdit>,
}

impl MutationPlan {
    /// Validate all edits without writing anything.
    pub fn validate(&self) -> Result<(), Vec<PlanError>> {
        let mut errors = Vec::new();
        let mut seen: HashSet<(&Path, &str)> = HashSet::new();

        for edit in &self.edits {
            if let Err(e) = edit.render() {
                errors.extend(e);
            }
            if !seen.insert((edit.path(), edit.target())) {
                errors.push(PlanError::DuplicateTarget {
                    path: edit.path().to_path_buf(),
                    marker: edit.target().to_string(),
                });
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Validate, then diff the plan against disk without writing.
    ///
    /// Use `format!("{report}")` for truncated output (first 5 diff lines per file),
    /// or `format!("{report:#}")` for full diffs.
    pub fn check(&self) -> Result<CheckReport, Vec<PlanError>> {
        self.validate()?;
        let mut report = CheckReport {
            drifted: Vec::new(),
            up_to_date: 0,
        };
        for edit in &self.edits {
            let rendered = edit.render()?;
            if rendered.is_up_to_date() {
                report.up_to_date += 1;
            } else {
                let on_disk = rendered.on_disk.unwrap_or_default();
                report.drifted.push(DriftEntry {
                    path: edit.path().to_path_buf(),
                    diff_lines: simple_diff(&on_disk, &rendered.planned),
                });
            }
        }
        Ok(report)
    }

    /// Validate, then apply all edits. Returns a report of what changed.
    pub fn apply(&self) -> Result<ApplyReport, Vec<PlanError>> {
        self.validate()?;
        let mut report = ApplyReport::default();
        for edit in &self.edits {
            // Rendered again for each edit, because an earlier one may have
            // changed another block of the same file.
            let rendered = edit.render()?;
            if rendered.is_up_to_date() {
                report.unchanged += 1;
                continue;
            }
            let path = edit.path();
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| vec![io_error(path, e)])?;
            }
            std::fs::write(path, &rendered.planned).map_err(|e| vec![io_error(path, e)])?;
            println!("  wrote {}", path.display());
            report.written += 1;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use tempfile::NamedTempFile;

    fn tmp_file(content: &str) -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        f.write_all(content.as_bytes()).unwrap();
        f
    }

    #[test]
    fn validate_passes_for_valid_replace_block() {
        let f = tmp_file("before\n<!-- START -->\nold\n<!-- END -->\nafter");
        let plan = MutationPlan {
            edits: vec![FileEdit::ReplaceBlock {
                path: f.path().to_path_buf(),
                start_marker: "<!-- START -->".into(),
                end_marker: "<!-- END -->".into(),
                content: "new".into(),
            }],
        };
        assert!(plan.validate().is_ok());
    }

    #[test]
    fn validate_fails_for_missing_file() {
        let plan = MutationPlan {
            edits: vec![FileEdit::Overwrite {
                path: PathBuf::from("/nonexistent/file.txt"),
                content: "x".into(),
            }],
        };
        let errors = plan.validate().unwrap_err();
        assert_eq!(errors.len(), 1);
        assert!(matches!(&errors[0], PlanError::FileNotFound { .. }));
    }

    #[test]
    fn validate_fails_for_missing_start_marker() {
        let f = tmp_file("no markers here");
        let plan = MutationPlan {
            edits: vec![FileEdit::ReplaceBlock {
                path: f.path().to_path_buf(),
                start_marker: "<!-- START -->".into(),
                end_marker: "<!-- END -->".into(),
                content: "new".into(),
            }],
        };
        let errors = plan.validate().unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| matches!(e, PlanError::MarkerNotFound { .. }))
        );
    }

    #[test]
    fn validate_fails_for_duplicate_marker_target() {
        let f = tmp_file("<!-- START -->\nold\n<!-- END -->");
        let path = f.path().to_path_buf();
        let plan = MutationPlan {
            edits: vec![
                FileEdit::ReplaceBlock {
                    path: path.clone(),
                    start_marker: "<!-- START -->".into(),
                    end_marker: "<!-- END -->".into(),
                    content: "first".into(),
                },
                FileEdit::ReplaceBlock {
                    path,
                    start_marker: "<!-- START -->".into(),
                    end_marker: "<!-- END -->".into(),
                    content: "second".into(),
                },
            ],
        };
        let errors = plan.validate().unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| matches!(e, PlanError::DuplicateTarget { .. }))
        );
    }

    #[test]
    fn apply_replace_block_updates_content() {
        let f = tmp_file("before\n<!-- START -->\nold\n<!-- END -->\nafter");
        let plan = MutationPlan {
            edits: vec![FileEdit::ReplaceBlock {
                path: f.path().to_path_buf(),
                start_marker: "<!-- START -->".into(),
                end_marker: "<!-- END -->".into(),
                content: "new content".into(),
            }],
        };
        let report = plan.apply().unwrap();
        assert_eq!(report.written, 1);
        assert_eq!(report.unchanged, 0);
        let result = std::fs::read_to_string(f.path()).unwrap();
        assert!(result.contains("new content"));
        assert!(result.contains("before"));
        assert!(result.contains("after"));
    }

    #[test]
    fn apply_overwrite_replaces_file() {
        let f = tmp_file("old content");
        let plan = MutationPlan {
            edits: vec![FileEdit::Overwrite {
                path: f.path().to_path_buf(),
                content: "new content".into(),
            }],
        };
        let report = plan.apply().unwrap();
        assert_eq!(report.written, 1);
        let result = std::fs::read_to_string(f.path()).unwrap();
        assert_eq!(result, "new content");
    }

    #[test]
    fn apply_skips_unchanged_file() {
        let f = tmp_file("before\n<!-- START -->\nold\n<!-- END -->\nafter");
        let plan = MutationPlan {
            edits: vec![FileEdit::ReplaceBlock {
                path: f.path().to_path_buf(),
                start_marker: "<!-- START -->".into(),
                end_marker: "<!-- END -->".into(),
                content: "old".into(),
            }],
        };
        let report = plan.apply().unwrap();
        assert_eq!(report.written, 0);
        assert_eq!(report.unchanged, 1);
    }

    #[test]
    fn apply_create_or_replace_creates_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new-file.md");
        let plan = MutationPlan {
            edits: vec![FileEdit::CreateOrReplaceBlock {
                path: path.clone(),
                start_marker: "<!-- START -->".into(),
                end_marker: "<!-- END -->".into(),
                content: "body".into(),
                template: "# Title\n\n<!-- START -->\n<!-- END -->\n".into(),
            }],
        };
        let report = plan.apply().unwrap();
        assert_eq!(report.written, 1);
        let result = std::fs::read_to_string(&path).unwrap();
        assert!(result.contains("body"));
        assert!(result.contains("# Title"));
    }

    #[test]
    fn check_reports_no_drift_when_up_to_date() {
        let f = tmp_file("before\n<!-- START -->\nold\n<!-- END -->\nafter");
        let plan = MutationPlan {
            edits: vec![FileEdit::ReplaceBlock {
                path: f.path().to_path_buf(),
                start_marker: "<!-- START -->".into(),
                end_marker: "<!-- END -->".into(),
                content: "old".into(),
            }],
        };
        let report = plan.check().unwrap();
        assert!(!report.has_drift());
        assert_eq!(report.up_to_date, 1);
    }

    #[test]
    fn check_reports_drift_when_content_differs() {
        let f = tmp_file("before\n<!-- START -->\nold\n<!-- END -->\nafter");
        let plan = MutationPlan {
            edits: vec![FileEdit::ReplaceBlock {
                path: f.path().to_path_buf(),
                start_marker: "<!-- START -->".into(),
                end_marker: "<!-- END -->".into(),
                content: "new content here".into(),
            }],
        };
        let report = plan.check().unwrap();
        assert!(report.has_drift());
        assert_eq!(report.drifted.len(), 1);
    }

    #[test]
    fn check_truncates_diff_when_not_verbose() {
        let old_lines = (0..20)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let new_lines = (0..20)
            .map(|i| format!("changed{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let file_content = format!("<!-- S -->\n{old_lines}\n<!-- E -->");
        let f = tmp_file(&file_content);
        let plan = MutationPlan {
            edits: vec![FileEdit::ReplaceBlock {
                path: f.path().to_path_buf(),
                start_marker: "<!-- S -->".into(),
                end_marker: "<!-- E -->".into(),
                content: new_lines,
            }],
        };
        let report = plan.check().unwrap();
        let output = format!("{report}");
        assert!(output.contains("..."));
        assert!(output.contains("--verbose"));
    }

    #[test]
    fn check_shows_full_diff_when_verbose() {
        let f = tmp_file("<!-- S -->\nold1\nold2\nold3\nold4\nold5\nold6\nold7\n<!-- E -->");
        let plan = MutationPlan {
            edits: vec![FileEdit::ReplaceBlock {
                path: f.path().to_path_buf(),
                start_marker: "<!-- S -->".into(),
                end_marker: "<!-- E -->".into(),
                content: "new1\nnew2\nnew3\nnew4\nnew5\nnew6\nnew7".into(),
            }],
        };
        let report = plan.check().unwrap();
        let output = format!("{report:#}");
        assert!(!output.contains("--verbose"));
    }

    #[test]
    fn validate_allows_create_or_replace_on_missing_file() {
        let plan = MutationPlan {
            edits: vec![FileEdit::CreateOrReplaceBlock {
                path: PathBuf::from("/tmp/test-plan-nonexistent.md"),
                start_marker: "<!-- START -->".into(),
                end_marker: "<!-- END -->".into(),
                content: "body".into(),
                template: "# Title\n\n<!-- START -->\n<!-- END -->\n".into(),
            }],
        };
        assert!(plan.validate().is_ok());
    }
}
