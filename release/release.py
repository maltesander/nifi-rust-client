#!/usr/bin/env python3
"""Release nifi-openapi-gen, nifi-rust-client and nifictl together.

All three crates share one version and one git tag, vX.Y.Z. Pushing the tag
starts .github/workflows/release.yml, which publishes the crates to crates.io
in dependency order and creates the GitHub release.

Usage:
    release.py <major|minor|patch> --message MSG [--no-edit] [--no-push] [--skip-integration]
    release.py <major|minor|patch> --dry-run

See AGENTS.md, section "Releases".
"""

import argparse
import os
import re
import shlex
import subprocess
import sys
import time
from dataclasses import dataclass
from datetime import date
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO_URL = "https://github.com/maltesander/nifi-rust-client"


@dataclass(frozen=True)
class Crate:
    name: str
    old_tag_prefix: str  # prefix of the per-crate tags used before the shared version
    paths: tuple  # commits touching these paths go into this crate's changelog

    @property
    def cargo_toml(self):
        return ROOT / "crates" / self.name / "Cargo.toml"

    @property
    def changelog(self):
        return ROOT / "crates" / self.name / "CHANGELOG.md"


# In publish order: each crate depends on the ones before it.
CRATES = (
    Crate("nifi-openapi-gen", "gen", ("crates/nifi-openapi-gen/",)),
    Crate("nifi-rust-client", "client", ("crates/nifi-rust-client/", "tests/")),
    Crate("nifictl", "ctl", ("crates/nifictl/",)),
)
PACKAGES = [arg for crate in CRATES for arg in ("-p", crate.name)]

CATEGORIES = ("Breaking Changes", "Added", "Changed", "Fixed", "Documentation", "Tests")
COMMIT_CATEGORY = {
    "feat": "Added",
    "fix": "Fixed",
    "perf": "Changed",
    "refactor": "Changed",
    "docs": "Documentation",
    "test": "Tests",
}
# Commits with these scopes never affect users.
EXCLUDED_SCOPES = {"ci", "release", "rustfmt", "rust-analyzer"}

COMMIT_RE = re.compile(r"^(\w+)(?:\(([^)]*)\))?(!)?\s*:\s*(.+)$")
BREAKING_FOOTER_RE = re.compile(r"^BREAKING[ -]CHANGE:", re.MULTILINE)
VERSION_RE = re.compile(r'^version = "(\d+)\.(\d+)\.(\d+)"', re.MULTILINE)


def fail(message):
    sys.exit(f"ERROR: {message}")


def run(*cmd):
    """Run a command and return its output. Exit if it fails."""
    result = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if result.returncode != 0:
        fail(f"{shlex.join(cmd)} failed\n{result.stderr}")
    return result.stdout.strip()


def run_live(*cmd):
    """Run a command with its output shown. Exit if it fails."""
    print(f"\n$ {shlex.join(cmd)}", flush=True)
    start = time.monotonic()
    if subprocess.run(cmd, cwd=ROOT).returncode != 0:
        fail(
            f"{shlex.join(cmd)} failed. Nothing was committed or pushed.\n"
            "To undo the version bump: git restore ."
        )
    print(f"  ok ({time.monotonic() - start:.0f}s)", flush=True)


# --- Versions ---------------------------------------------------------------


def read_version(crate):
    match = VERSION_RE.search(crate.cargo_toml.read_text())
    if not match:
        fail(f"no version found in {crate.cargo_toml}")
    return tuple(int(part) for part in match.groups())


def bump(version, part):
    major, minor, patch = version
    return {
        "major": (major + 1, 0, 0),
        "minor": (major, minor + 1, 0),
        "patch": (major, minor, patch + 1),
    }[part]


def fmt(version):
    return ".".join(str(part) for part in version)


def set_versions(text, new_version):
    """Set a manifest's own version and its pins on the other released crates."""
    text, count = VERSION_RE.subn(f'version = "{new_version}"', text, count=1)
    if count != 1:
        fail("no package version found in manifest")
    names = "|".join(re.escape(crate.name) for crate in CRATES)
    return re.sub(
        rf'^((?:{names}) = \{{[^}}\n]*version = ")[^"]+(")',
        rf"\g<1>{new_version}\g<2>",
        text,
        flags=re.MULTILINE,
    )


# --- Changelogs -------------------------------------------------------------


def previous_tag(crate, old_version, tags):
    """The tag of the crate's last release, or None if it was never released."""
    for tag in (f"v{old_version}", f"{crate.old_tag_prefix}-v{old_version}"):
        if tag in tags:
            return tag
    return None


def categorize(commits):
    """Group (hash, message) pairs into changelog categories."""
    grouped = {}
    for commit, message in commits:
        match = COMMIT_RE.match(message.splitlines()[0]) if message else None
        if not match:
            continue
        kind, scope, bang, subject = match.groups()
        if scope in EXCLUDED_SCOPES:
            continue
        if bang or BREAKING_FOOTER_RE.search(message):
            category = "Breaking Changes"
        elif kind in COMMIT_CATEGORY:
            category = COMMIT_CATEGORY[kind]
        else:
            continue
        link = f"[{commit}]({REPO_URL}/commit/{commit})"
        grouped.setdefault(category, []).append(f"- {subject[0].upper()}{subject[1:]} ({link})")
    return grouped


def changelog_section(version, today, grouped):
    lines = [f"## [{version}] - {today}"]
    for category in CATEGORIES:
        if category in grouped:
            lines += ["", f"### {category}", "", *grouped[category]]
    if not grouped:
        lines += ["", "No user-facing changes. Released to keep the crate versions aligned."]
    return "\n".join(lines)


def insert_section(text, section, version, old_tag):
    """Add a release section and its comparison link to a changelog."""
    marker = "## [Unreleased]\n"
    if marker not in text:
        fail("changelog has no '## [Unreleased]' heading")
    head, rest = text.split(marker, 1)
    text = f"{head}{marker}\n{section}\n\n{rest.lstrip()}"

    target = f"{REPO_URL}/compare/{old_tag}...v{version}" if old_tag else f"{REPO_URL}/releases/tag/v{version}"
    links = f"[Unreleased]: {REPO_URL}/compare/v{version}...HEAD\n[{version}]: {target}\n"
    text, count = re.subn(r"^\[Unreleased\]: .*\n", lambda _: links, text, count=1, flags=re.MULTILINE)
    return text if count else f"{text.rstrip()}\n\n{links}"


def commits_since(tag, paths):
    range_ = f"{tag}..HEAD" if tag else "HEAD"
    log = run("git", "log", range_, "--format=%h%x1f%B%x1e", "--", *paths)
    records = (record.strip() for record in log.split("\x1e"))
    return [tuple(record.split("\x1f", 1)) for record in records if record]


# --- Release steps ----------------------------------------------------------


def preflight(tag, tags):
    if run("git", "status", "--porcelain"):
        fail("the working tree is not clean")
    if run("git", "branch", "--show-current") != "main":
        fail("releases are made from main")
    if tag in tags:
        fail(f"tag {tag} already exists")
    run("git", "fetch", "origin", "main")
    if run("git", "rev-list", "--count", "HEAD..origin/main") != "0":
        fail("main is behind origin/main, pull first")


def checks(skip_integration):
    clippy = ("--all-targets", "--", "-D", "warnings")
    steps = [
        ("cargo", "test", "--workspace", "--all-features", "--exclude", "nifi-integration-tests"),
        ("cargo", "test", "-p", "nifi-rust-client"),  # static mode, hidden by --all-features
        ("cargo", "test", "-p", "nifi-integration-tests"),
        ("cargo", "clippy", "--workspace", "--all-features", "--exclude", "nifi-integration-tests", *clippy),
        ("cargo", "clippy", "-p", "nifi-rust-client", *clippy),
        ("pre-commit", "run", "--all-files"),
        ("cargo", "publish", "--dry-run", "--allow-dirty", *PACKAGES),
    ]
    if not skip_integration:
        steps.append(("./tests/run.sh",))
    return steps


def edit(paths):
    editor = os.environ.get("EDITOR", "vi")
    if subprocess.run([*shlex.split(editor), *map(str, paths)]).returncode != 0:
        fail("the editor reported an error. To undo the version bump: git restore .")


def parse_args():
    parser = argparse.ArgumentParser(description="Release all three crates with one version and tag.")
    parser.add_argument("bump", choices=["major", "minor", "patch"])
    parser.add_argument("--message", help="annotation for the git tag (required unless --dry-run)")
    parser.add_argument("--dry-run", action="store_true", help="print the plan and changelogs, change nothing")
    parser.add_argument("--no-edit", action="store_true", help="do not open the changelogs in $EDITOR")
    parser.add_argument("--no-push", action="store_true", help="commit and tag locally, but do not push")
    parser.add_argument("--skip-integration", action="store_true", help="skip the tests that need a live NiFi")
    args = parser.parse_args()
    if not args.dry_run and not args.message:
        parser.error("--message is required unless --dry-run is set")
    return args


def main():
    args = parse_args()
    old_versions = {crate.name: read_version(crate) for crate in CRATES}
    version = fmt(bump(max(old_versions.values()), args.bump))
    tag = f"v{version}"
    tags = set(run("git", "tag", "--list").splitlines())

    print(f"Release {tag}")
    for crate in CRATES:
        print(f"  {crate.name}: {fmt(old_versions[crate.name])} -> {version}")

    if not args.dry_run:
        preflight(tag, tags)

    for crate in CRATES:
        old_tag = previous_tag(crate, fmt(old_versions[crate.name]), tags)
        section = changelog_section(
            version, date.today().isoformat(), categorize(commits_since(old_tag, crate.paths))
        )
        if args.dry_run:
            print(f"\n=== {crate.name} (since {old_tag or 'the beginning'})\n\n{section}")
            continue
        crate.cargo_toml.write_text(set_versions(crate.cargo_toml.read_text(), version))
        crate.changelog.write_text(insert_section(crate.changelog.read_text(), section, version, old_tag))

    steps = checks(args.skip_integration)
    if args.dry_run:
        print("\nChecks that would run:")
        for step in steps:
            print(f"  {shlex.join(step)}")
        return

    # Refresh the lockfile entries of our own crates only, then the versions
    # in the README and lib.rs examples.
    run_live("cargo", "update", "--workspace")
    run_live("cargo", "run", "-q", "-p", "nifi-openapi-gen")
    if not args.no_edit:
        edit([crate.changelog for crate in CRATES])
    for step in steps:
        run_live(*step)

    run("git", "commit", "--all", "--message", f"chore(release): {tag}")
    run("git", "tag", "--annotate", tag, "--message", args.message)
    push = ("git", "push", "--atomic", "origin", "main", tag)
    undo = f"git tag -d {tag} && git reset HEAD~1"
    if args.no_push:
        print(f"\nCommitted and tagged {tag} locally.\n  To publish: {shlex.join(push)}\n  To undo: {undo}")
        return
    if subprocess.run(push, cwd=ROOT).returncode != 0:
        fail(f"push failed, nothing was published.\n  To retry: {shlex.join(push)}\n  To undo: {undo}")
    print(f"\nPushed {tag}. CI now publishes the crates: {REPO_URL}/actions")


if __name__ == "__main__":
    main()
