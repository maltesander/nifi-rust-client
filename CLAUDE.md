# Project Rules

Read and follow @AGENTS.md. It contains the architecture, rules and traps.

## Rules

- Ask before updating @AGENTS.md when architecture or patterns change. Keep it short: only what an
  agent cannot see in the code.
- Look up the NiFi API in the local OpenAPI specs under `crates/nifi-openapi-gen/specs/`.
- Add unit, wiremock or integration tests for new functionality.
- Update the affected README.md for every user-visible change.

## Scope

- Do not modify files outside the scope of the current task.
- Do not add features, refactoring or "improvements" beyond what was asked.
- Ask if you are unsure whether something is in scope.

## Reading files

Locate first, then read only what you need:

- Search with `grep`, then read the lines around the match. Do not read files over 50 KB whole.
- Use `jq` for JSON (the specs are over 1 MB each) and `yq` for YAML.
- Skip `target/`, `.worktrees/` and `specs/` in searches.
- Check your edits with `git diff` instead of reading the file again.
