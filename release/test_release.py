"""Unit tests for release.py. Run with: python3 -m unittest discover release"""

import unittest

import release


class VersionTests(unittest.TestCase):
    def test_bump(self):
        self.assertEqual(release.bump((0, 17, 3), "patch"), (0, 17, 4))
        self.assertEqual(release.bump((0, 17, 3), "minor"), (0, 18, 0))
        self.assertEqual(release.bump((0, 17, 3), "major"), (1, 0, 0))

    def test_set_versions_updates_package_and_internal_pins_only(self):
        manifest = (
            '[package]\nname = "nifictl"\nversion = "0.6.0"\n\n[dependencies]\n'
            'serde = { version = "0.6.0" }\n'
            'nifi-rust-client = { path = "../nifi-rust-client", version = "0.17.0", features = ["dynamic"] }\n'
        )
        updated = release.set_versions(manifest, "0.18.0")
        self.assertIn('name = "nifictl"\nversion = "0.18.0"', updated)
        self.assertIn('nifi-rust-client", version = "0.18.0", features', updated)
        self.assertIn('serde = { version = "0.6.0" }', updated)


class ChangelogTests(unittest.TestCase):
    def test_categorize(self):
        grouped = release.categorize([
            ("a1", "feat(client): add thing"),
            ("a2", "perf(client): go faster"),
            ("a3", "fix(ctl): correct output format"),
            ("a4", "fix(client)!: change type"),
            ("a5", "refactor(client): move thing\n\nBREAKING CHANGE: renamed"),
            ("a6", "chore: tidy up"),
            ("a7", "fix(ci): repair job"),
            ("a8", "not a conventional commit"),
        ])
        text = {category: " ".join(lines) for category, lines in grouped.items()}
        self.assertEqual(set(text), {"Added", "Changed", "Fixed", "Breaking Changes"})
        self.assertIn("Correct output format", text["Fixed"])
        self.assertIn("Change type", text["Breaking Changes"])
        self.assertIn("Move thing", text["Breaking Changes"])

    def test_previous_tag_prefers_the_shared_tag(self):
        crate = release.CRATES[2]
        self.assertEqual(release.previous_tag(crate, "0.6.0", {"ctl-v0.6.0"}), "ctl-v0.6.0")
        self.assertEqual(release.previous_tag(crate, "0.18.0", {"v0.18.0", "ctl-v0.18.0"}), "v0.18.0")
        self.assertIsNone(release.previous_tag(crate, "0.1.0", set()))

    def test_insert_section(self):
        old = (
            "# Changelog\n\n## [Unreleased]\n\n## [0.6.0] - 2026-09-21\n\n- Old\n\n"
            f"[Unreleased]: {release.REPO_URL}/compare/ctl-v0.6.0...HEAD\n"
            f"[0.6.0]: {release.REPO_URL}/compare/ctl-v0.5.0...ctl-v0.6.0\n"
        )
        new = release.insert_section(old, "## [0.18.0] - 2027-01-01\n\n- New", "0.18.0", "ctl-v0.6.0")
        self.assertIn("## [Unreleased]\n\n## [0.18.0] - 2027-01-01\n\n- New\n\n## [0.6.0]", new)
        self.assertIn("compare/v0.18.0...HEAD\n[0.18.0]: ", new)
        self.assertIn("compare/ctl-v0.6.0...v0.18.0\n[0.6.0]", new)


if __name__ == "__main__":
    unittest.main()
