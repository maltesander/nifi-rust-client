#!/usr/bin/env bash
# Runs inside `cargo release`, after the version bump and before the commit.
# If a step fails, nothing is committed. Undo the bump with `git restore .`.
#
# Set SKIP_LIVE_TESTS=1 to leave out the tests against a real NiFi.
set -euo pipefail
cd "$WORKSPACE_ROOT"

changelog=(git-cliff --unreleased --tag "v$NEW_VERSION")
if [[ "$DRY_RUN" == "true" ]]; then
    "${changelog[@]}" --strip all
    exit
fi

"${changelog[@]}" --prepend CHANGELOG.md
cargo run -q -p nifi-openapi-gen # updates the version in the README examples

# Lints first, then all tests in both modes, then the crates as published.
pre-commit run --all-files
pre-commit run --all-files --hook-stage pre-push
cargo package --allow-dirty -p nifi-openapi-gen -p nifi-rust-client -p nifictl
if [[ "${SKIP_LIVE_TESTS:-}" != 1 ]]; then
    ./tests/run.sh
fi
