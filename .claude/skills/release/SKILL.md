---
name: release
description: Release nifi-openapi-gen, nifi-rust-client and nifictl to crates.io with one shared version and tag.
disable-model-invocation: true
argument-hint: "[major|minor|patch]"
---

# Release all three crates

Publishing to crates.io cannot be undone. A bad version can only be yanked.

1. **Check the starting point.** The branch is `main`, the tree is clean and CI is green:
   `gh run list --branch main --limit 3`.
2. **Choose the bump.** Use `$ARGUMENTS` if given. Otherwise run
   `python3 release/release.py minor --dry-run` and read the changelogs. While the version is
   `0.x`, any entry under "Breaking Changes" needs `minor`. New features or a new NiFi version
   also get `minor`. Only fixes get `patch`.
3. **Confirm with the user.** Show the version, the three changelog sections and the tag
   message. Wait for an explicit yes before continuing.
4. **Run it.** `python3 release/release.py <bump> --no-edit --message "<summary>"`. This runs
   every check, including the tests against a live NiFi in Docker, so run it in the
   background. It then commits, tags and pushes.
   - If a check fails, nothing was committed. Run `git restore .`, fix the cause in a separate
     commit and start again. Do not use `--skip-integration` unless the user asks for it.
5. **Watch CI.** `gh run watch` on the Release workflow. If publishing stops halfway, re-run
   the failed job with `gh run rerun <id> --failed`. Crates already on crates.io are skipped.
6. **Verify.** Each crate shows the new version on crates.io, and the GitHub release has
   notes and three `*.cdx.json` files.
