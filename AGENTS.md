# AGENTS

Rust client library, CLI and code generator for the Apache NiFi 2.x REST API. This file holds
what you cannot easily see in the code: rules, traps and where to look. Usage is documented in
the crate READMEs.

## Layout

```
crates/nifi-openapi-gen/   Generator. Runs from build.rs of the other crates.
  specs/x.y.z/             nifi-api.json and fn_names.txt per NiFi version
  src/parser.rs, content_type.rs, naming*.rs, non_additive_*.rs, canonical.rs
  src/emit/                Rust code emitters (method.rs is shared by both modes)
  src/docs/, src/repo/     Update READMEs, Cargo features and other files in the repo
crates/nifi-rust-client/   Library. client.rs, builder.rs, error.rs, wait.rs etc. are hand-written.
crates/nifictl/            CLI. Uses the client in dynamic mode.
tests/                     Integration tests against a real NiFi (Docker, not published)
release/                   Steps that `cargo release` runs, and the SBOM script
```

API methods and types are generated into `$OUT_DIR` and are not in git. To change them, edit the
generator, never the output. Text between `<!-- ..._START -->` and `<!-- ..._END -->` markers is
generated too: edit the template in `src/docs/` or `src/repo/`, then run
`cargo run -p nifi-openapi-gen`.

## Commands

| Task | Command |
|------|---------|
| Everything except static mode | `cargo test --workspace --all-features --exclude nifi-integration-tests` |
| Static client tests | `cargo test -p nifi-rust-client` |
| One NiFi version | `cargo test -p nifi-rust-client --no-default-features --features nifi-2-9-0` |
| Generated files up to date | `cargo run -p nifi-openapi-gen -- --check` |
| Before every commit | `pre-commit run --all-files` |
| Real NiFi | `./tests/run.sh` (add `--skip-cleanup` to keep it running) |

- **Always run both of the first two.** `nifictl` turns on the `dynamic` feature, and Cargo then
  enables it for the whole build. That removes the static API, so a workspace build silently skips
  the static tests.
- `cargo test --workspace` without the `--exclude` does not compile, for the same reason.
- Git hooks may not be installed, so do not assume that a commit was checked.
- Put extra build directories under `target/`, not under `/tmp`.

Procedures: use the `add-nifi-version` skill for a new NiFi version and `/release` for a release.

## Style

- No en or em dashes inside sentences in docs, comments, messages or commits. Use a comma,
  parentheses or a new sentence. They are fine in lists such as "`name` — description".
- Comments state the current rule and the reason. No history, ticket or phase names.
- `unwrap`, `expect` and `panic!` are denied outside tests, except in the generator, which stops the
  build on purpose.
- Conventional commits. They become the changelog, so never edit a `CHANGELOG.md` by hand.

## The two modes

| | Static (default) | Dynamic (`dynamic` feature) |
|---|---|---|
| Client | `NifiClient` | `DynamicClient`, detects the server version |
| API | One NiFi version, chosen by feature `nifi-x-y-z` | All versions merged, checked at runtime |
| Enum fields | Rust enums | `Option<String>` plus a helper enum with `as_str` and `from_wire` |

- Static mode allows exactly one version feature. Users need `default-features = false` to pick one
  other than the latest.
- The two modes are never compiled together. Write shared helpers once against `mode::Client` and
  `mode::types` (`src/mode.rs`), and re-export them with a `_dynamic` suffix in dynamic mode.
  `bulk.rs` is the shortest example.
- "Latest" means highest by semver. `2.10.0` sorts before `2.6.0` as a string, which has caused bugs.
- `src/dynamic/{client,strategy}.rs` are copied into `$OUT_DIR` by `build.rs`.

## Client rules

- **All requests go through `execute` or `send` in `client.rs`**, which add auth, proxy and
  request-id headers, log once, check the status and retry. Do not log requests anywhere else.
  `login` is the exception, because it has no token yet.
- **Retries need a policy.** `GET`, `PUT` and `DELETE` are repeated on network errors, 408, 429 and
  5xx. `POST` only if no connection was made, or on 429 and 503, because NiFi may already have done
  the work. Invalid JSON is never retried. A 401 triggers one new login and one repeat.
- **Never log or `Debug`-print secrets**, including passwords inside URLs.
- **Path parameters** are percent-encoded by `src/url.rs`. `.` and `..` are rejected. Only params
  whose spec pattern is `.+` or `.*` may contain `/` (today: `{resource}` in `/policies`).
- Missing response fields give `NifiError::MissingField` with a dotted path. Use `require!`.
- Date-time fields are `FlexibleString`, because NiFi 2.6 sends strings and 2.9+ sends numbers.
- `application/octet-stream` and `*/*` responses get a second `_stream` method.

## Generator rules

**The generator must stop on anything it does not understand.** Do not add a `_ =>` arm, a default
or a golden-file edit to get past a panic. The message says what to add and where. Decide first
whether the change is safe for old and new servers.

| Panic or failing test | Fix |
|---|---|
| Unknown content type | Variant in `content_type.rs`, then every `match` the compiler reports, plus a wiremock test |
| Unknown schema type or path pattern | New arm in `parser.rs` |
| Unsupported method, body and response combination | `select_helper` in `emit/method.rs` |
| Two operations with one name, or a renamed method | `NAMING_OVERRIDES` in `naming_overrides.rs` |
| Non-additive change between versions | `NonAdditiveOverrides::approved()` in `non_additive_overrides.rs` |
| New field that may be unset | `FIELD_PRESENCE_OVERRIDES` in `emit/integration/overrides.rs` |
| Live availability test hits a missing resource | `ENDPOINT_OVERRIDES` in the same file |

- Choose helpers by `response_kind`, not by whether `response_type` is set. Inline JSON schemas have
  no type name and must still return `serde_json::Value`. This mistake has been made twice.
- If a response offers JSON and something else, JSON wins.
- The non-additive check runs only in the `generate` binary (`--check` in CI), not in `build.rs`.
- `build_api` and `specs_dir()` are called by the published build scripts. Keep them compatible.

## nifictl rules

- **A new API tag needs two edits:** the `Commands` enum in `cli.rs` and a `dispatch_uniform!` arm in
  `dispatch.rs`. The list is explicit because the hand-written `flow` commands share a name with a
  generated resource. The test `help_lists_all_generated_resources` catches a missing one.
- Global flags apply to every subcommand, so a subcommand cannot define its own `--output`. Use
  `--output-file`.
- The cached token belongs to one URL and username and must never be sent anywhere else.
- Flags beat environment variables, which beat the active context. A context named with `--context`
  beats the variables, so that they never reach another server.
- `--dry-run` sends nothing, for `GET` as well. Check all input before the first write.
- Upload endpoints are not generated. Hand-written commands in `porcelain/` cover the useful ones.
- Tests must use a temporary `HOME`, never the real `~/.nifictl`.

## Releases

All three crates share one version and one tag, `vX.Y.Z`. `cargo release` bumps the version, runs
`release/prepare.sh` (changelog and all checks), commits, tags and pushes. The tag starts
`.github/workflows/release.yml`, which publishes the crates in order and creates a GitHub release
with SBOMs. A failed run can be repeated, because published crates are skipped.

git-cliff builds `CHANGELOG.md` from the commits (`cliff.toml`). Types other than `feat`, `fix`,
`perf`, `refactor` and `docs`, and the scopes `ci`, `release`, `rustfmt` and `rust-analyzer`, are left
out. Mark a commit that users must react to with `!` and describe the change in `UPGRADING.md`.
Releases before 0.18.0 had one tag and one changelog per crate.

## References

- NiFi API: search `crates/nifi-openapi-gen/specs/<version>/nifi-api.json` with `jq`. The
  [HTML docs](https://nifi.apache.org/nifi-docs/rest-api.html) are very large.
- What changed between NiFi versions: `NIFI_API_CHANGES.md`
