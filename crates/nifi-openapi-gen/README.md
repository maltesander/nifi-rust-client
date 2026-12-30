# nifi-openapi-gen

The code generator behind [`nifi-rust-client`](../nifi-rust-client/). It reads NiFi's OpenAPI specs
and writes the Rust API. The client runs it from `build.rs`.

> ⚠️ **You probably do not need this crate directly.** Only the items under [Stability](#stability)
> are covered by semver.

## Stability

These items are stable within a `0.x` minor version. Use them from a `build.rs`:

- `nifi_openapi_gen::build_api::GenerateConfig` and `GenerateConfig::from_specs_dir`
- `nifi_openapi_gen::build_api::generate_client`
- `nifi_openapi_gen::build_api::generate_integration_tests`
- `nifi_openapi_gen::specs_dir()`
- The files written to `out_dir`: `generated_lib.rs`, `newest.rs`, `api/*.rs`, `types/*.rs`

Everything else is public only so that this repo's own tests can use it. It is hidden on docs.rs and
can change in any release.

## What it generates

`build.rs` in the client writes this code to `$OUT_DIR`. It is not checked in:

- `types/<tag>.rs` — the data types of all versions
- `api/<tag>.rs` — the methods of all versions
- `newest.rs` — the newest version that the client knows
- `generated_lib.rs` — the module declarations that `lib.rs` includes

All versions are merged into one API. What the oldest version does not have gets a
`#[cfg(feature = "nifi-x-y-z")]` and a "Since NiFi x.y.z" in its documentation. Endpoints and query
parameters that not every version has also check the version of the server before the request. API
that NiFi removes stays and is marked as removed.

The code is formatted with `prettyplease`.

## Running the generator

The `generate` binary does not write Rust API code. It updates the files in this repo that depend on
the specs:

- `README.md` — the table of supported versions
- `NIFI_API_CHANGES.md` — the API changes per version
- `crates/nifi-rust-client/README.md` and `src/lib.rs` — supported versions, dependency example and feature flags
- `crates/nifi-rust-client/Cargo.toml` — the version features
- `tests/COVERAGE.md` — which API additions have an integration test
- `tests/docker-compose.yml` — the default NiFi image
- `specs/<version>/fn_names.txt` — the method names of each version

```bash
cargo run -p nifi-openapi-gen

# Only check that everything is up to date
cargo run -p nifi-openapi-gen -- --check
```

In the Markdown files, only the text between the `<!-- ..._START -->` and `<!-- ..._END -->` markers
is replaced.

## Specs

Specs live in `specs/<version>/nifi-api.json`. The latest version is the default.

### Fetching a spec

Run these commands from the root of the repo:

```bash
# From a running NiFi
./crates/nifi-openapi-gen/scripts/fetch-nifi-spec.sh

# From the release archive on apache.org, without a running NiFi
NIFI_VERSION=x.y.z NIFI_SOURCE=dist ./crates/nifi-openapi-gen/scripts/fetch-nifi-spec.sh

# From an archive you already have
NIFI_SOURCE=dist NIFI_DIST_ZIP=~/Downloads/nifi-x.y.z-bin.zip \
  ./crates/nifi-openapi-gen/scripts/fetch-nifi-spec.sh
```

The spec is saved under the version that the server or archive reports. If you set `NIFI_VERSION`
and it does not match, nothing is saved.

The script has three methods. By default it tries them in this order. Set `NIFI_SOURCE` to use only
one:

| `NIFI_SOURCE` | Method | Requires |
|---|---|---|
| `docker` | Copy the spec out of the running `nifi` container | NiFi started with `tests/docker-compose.yml` |
| `http` | Log in and download the spec | A reachable NiFi that serves the spec. NiFi 2.13.0 does not. |
| `dist` | Extract the spec from `nifi-<version>-bin.zip` | `NIFI_VERSION` or `NIFI_DIST_ZIP` |

Use `dist` when a release is out but its Docker image is not. The download is about 800 MB and is
cached in `$NIFI_DIST_CACHE` (default `target/nifi-dist-cache`). The script checks its SHA-512
checksum on every run and stops if the checksum is wrong or cannot be fetched.

All other settings are listed at the top of the script.

## Adding a NiFi version

```bash
# 1. Fetch the spec (see above for the other methods)
NIFI_VERSION=x.y.z NIFI_SOURCE=dist ./crates/nifi-openapi-gen/scripts/fetch-nifi-spec.sh

# 2. Update the files in this repo
cargo run -p nifi-openapi-gen

# 3. Check that the client builds and the tests pass
cargo test --workspace --all-features
cargo test -p nifi-rust-client --no-default-features

# 4. Commit everything that changed
git add crates/nifi-openapi-gen/specs/x.y.z \
        crates/nifi-rust-client/{Cargo.toml,README.md,src/lib.rs} \
        tests/{COVERAGE.md,docker-compose.yml} \
        README.md NIFI_API_CHANGES.md
```

The fetched file has no newline at the end. The pre-commit hook adds one when you commit.

If the generator or a test stops with an error about a new shape in the spec, see
[AGENTS.md](../../AGENTS.md) for what to do.

## Generated doc comments

Methods and types get their documentation from the spec:

- The `summary` and `description` of an endpoint become the method's doc comment.
- `# Returns` and `# Errors` list the documented HTTP status codes.
- `# Permissions` lists the NiFi policies that the caller needs.
- Fields marked `readOnly` are documented as "Read-only". They are still sent if you set them.

## Architecture

| Module | Responsibility |
|--------|---------------|
| `src/build_api.rs` | Entry points for `build.rs` |
| `src/bin/generate.rs` | Updates the files in this repo |
| `src/bin/openapi_diff.rs` | Compares two specs (needs `--features cli`) |
| `src/parser.rs`, `src/parser_strict.rs` | Read a spec and reject shapes the generator does not know |
| `src/content_type.rs` | The request and response content types that are supported |
| `src/naming.rs`, `src/naming_overrides.rs` | Choose method names |
| `src/canonical.rs` | Merges all versions into one API |
| `src/non_additive_detector.rs`, `src/non_additive_overrides.rs` | Find incompatible changes between versions |
| `src/diff/` | Compares two parsed specs |
| `src/plan.rs`, `src/layout.rs` | Plan and apply file changes, and know where the files are |
| `src/version_ranges.rs` | Turns lists of versions into "since" and "removed in" |
| `src/emit/client/` | Writes the API of the client |
| `src/emit/cli/` | Writes the `nifictl` subcommands |
| `src/emit/integration/` | Writes integration tests |
| `src/docs/` | Writes the generated parts of the Markdown files |
| `src/repo/` | Updates Cargo features, `lib.rs`, golden files and the Docker image tag |

## OpenAPI diff tool

`openapi-diff` compares two specs or summarizes one. Run it from the root of the repo:

```bash
SPECS=crates/nifi-openapi-gen/specs

# Show added, removed and changed endpoints and types
cargo run -p nifi-openapi-gen --features cli --bin openapi-diff -- \
  compare $SPECS/2.12.0/nifi-api.json $SPECS/2.13.0/nifi-api.json

# Count endpoints, types and tags
cargo run -p nifi-openapi-gen --features cli --bin openapi-diff -- \
  summary $SPECS/2.13.0/nifi-api.json
```

Add `--format json` for JSON output.
