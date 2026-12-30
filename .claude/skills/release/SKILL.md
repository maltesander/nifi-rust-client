---
name: release
description: Release nifi-openapi-gen, nifi-rust-client and nifictl to crates.io with one shared version and tag.
disable-model-invocation: true
argument-hint: "[major|minor|patch]"
---

# Release all three crates

Publishing to crates.io cannot be undone. A bad version can only be yanked.

1. **Check the starting point.** The branch is `main`, the tree is clean and CI is green:
   `gh run list --branch main --limit 3`. `cargo release --version` and `git-cliff --version`
   work (install with `cargo install cargo-release git-cliff --locked`).
2. **Choose the bump.** Use `$ARGUMENTS` if given. Otherwise run `cargo release minor`, which is a
   dry run and prints the changelog. While the version is `0.x`, any entry under "Breaking Changes"
   needs `minor`. New features or a new NiFi version also get `minor`. Only fixes get `patch`.
3. **Check `UPGRADING.md`.** It must describe every breaking change of this release.
4. **Confirm with the user.** Show the version and the changelog. Wait for an explicit yes before
   continuing.
5. **Run it.** `cargo release <bump> --execute --no-confirm`, in the background. It runs every
   check, including the tests against a live NiFi in Docker, then commits, tags and pushes.
   - If a check fails, nothing was committed. Run `git restore .`, fix the cause in a separate
     commit and start again. Do not set `SKIP_LIVE_TESTS` unless the user asks for it.
6. **Watch CI.** `gh run watch` on the Release workflow. If publishing stops halfway, re-run
   the failed job with `gh run rerun <id> --failed`. Crates already on crates.io are skipped.
7. **Verify.** Each crate shows the new version on crates.io, and the GitHub release has
   notes and three `*.cdx.json` files.
