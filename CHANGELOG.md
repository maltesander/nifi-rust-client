# Changelog

Changes to `nifi-rust-client`, `nifictl` and `nifi-openapi-gen`, which share one version since
0.18.0. This file is generated from the commit messages, so do not edit it by hand.

## [0.19.0] - 2026-12-30

[Upgrade notes](https://github.com/maltesander/nifi-rust-client/blob/v0.19.0/UPGRADING.md) and
[all changes since v0.18.0](https://github.com/maltesander/nifi-rust-client/compare/v0.18.0...v0.19.0)

### Breaking Changes

- **client:** Replace static and dynamic mode with one client ([896d0b0](https://github.com/maltesander/nifi-rust-client/commit/896d0b03551a338a0ce9fce96adde7eee790f0cd))
- **ctl:** Use the unified client and ignore version_strategy ([e8534d7](https://github.com/maltesander/nifi-rust-client/commit/e8534d7fb11901c1153a837e33ef11c34693b410))
- **nifictl:** Send the credentials of a context only to its server ([c607f1c](https://github.com/maltesander/nifi-rust-client/commit/c607f1ccf0e817252b294fa85ad8461da85684d9))

### Added

- **gen:** Derive version ranges from the merged specs ([f10203f](https://github.com/maltesander/nifi-rust-client/commit/f10203ff51eec800a63b7c790d5412fd187b7932))
- **gen:** Emit enums that keep unknown values ([2b21cc2](https://github.com/maltesander/nifi-rust-client/commit/2b21cc2b1ad92078e2980a15b2233f987d7f2b1d))
- **client:** Read the server version on demand ([7a224f7](https://github.com/maltesander/nifi-rust-client/commit/7a224f71a704977933e4b3aa2a5c69452578a2ec))
- **gen:** Emit one client for all NiFi versions ([b77c448](https://github.com/maltesander/nifi-rust-client/commit/b77c4482dbb1ad317a2128a91db1cc0649faee8a))

### Changed

- **gen:** Remove the emitters of the two modes ([ec3830d](https://github.com/maltesander/nifi-rust-client/commit/ec3830d69f33c8659cfcec4f89e0ae3b52094139))

### Fixed

- **client:** Share a failed version check between concurrent calls ([9188e68](https://github.com/maltesander/nifi-rust-client/commit/9188e680fa0a600f202fcda8d5daee140a06af7e))
- **gen:** Stop on changed parameters and duplicate method names ([cfbd3f6](https://github.com/maltesander/nifi-rust-client/commit/cfbd3f69c23dc74c2c50127f57f6764a2ea715ef))
- **gen:** Keep removed API in nifictl ([ab74bf7](https://github.com/maltesander/nifi-rust-client/commit/ab74bf7195db32b5574ace63639205e40e95b608))
- **client:** Limit the version text of the server ([3b45635](https://github.com/maltesander/nifi-rust-client/commit/3b45635eb9beb08ddd41d4c2be796370ab361502))

### Documentation

- Shorten the READMEs and describe the unified client ([2b2f8fd](https://github.com/maltesander/nifi-rust-client/commit/2b2f8fdb0cc6a14326dbde1f49963fd6060f6a21))
- Complete the upgrade notes ([3df49cf](https://github.com/maltesander/nifi-rust-client/commit/3df49cfbe869e103763a70695b6063346042b8be))

## [0.18.0] - 2026-12-30

[Upgrade notes](https://github.com/maltesander/nifi-rust-client/blob/v0.18.0/UPGRADING.md) and
[all changes since client-v0.17.0](https://github.com/maltesander/nifi-rust-client/compare/client-v0.17.0...v0.18.0)

### Breaking Changes

- **ctl:** Let --context beat the NIFI_* environment variables ([ac458ed](https://github.com/maltesander/nifi-rust-client/commit/ac458ed5fafe513c38b22fb7d19457622e8571d8))

### Added

- Add NiFi 2.13.0 support ([89b7d03](https://github.com/maltesander/nifi-rust-client/commit/89b7d03d83d1942c39e7a7a0e5e09519770ae65b))

### Changed

- **client:** Route all HTTP helpers through one request function ([177399d](https://github.com/maltesander/nifi-rust-client/commit/177399d2da0e032d43b1f58ade817ad8befcfc6a))
- **client:** Write wait, bulk and pagination helpers once for both modes ([4f70772](https://github.com/maltesander/nifi-rust-client/commit/4f70772cdbe5f66ef9de54b32e7f964043d5ce2f))
- **gen:** Remove dead code and unused environment variables ([79f5b1d](https://github.com/maltesander/nifi-rust-client/commit/79f5b1dbf5730d2442c401e00eac0e89d8297b13))
- **gen:** Render file edits in one place for check and apply ([a484562](https://github.com/maltesander/nifi-rust-client/commit/a484562f2351734b480901b38811b2efc88a994a))
- **gen:** Emit method bodies through one path for both modes ([6ec4a9a](https://github.com/maltesander/nifi-rust-client/commit/6ec4a9a7cce3a9142315b54dcc27c8e13c056356))
- **gen:** Share the type emitter between static and dynamic mode ([d320df3](https://github.com/maltesander/nifi-rust-client/commit/d320df34c66d2984801aac31088afa7a9ca379a0))

### Fixed

- **deps:** Upgrade dependencies and replace unmaintained humantime ([c7e36ba](https://github.com/maltesander/nifi-rust-client/commit/c7e36ba73ee990c46ec502461bf95983c15886da))
- **gen:** Never save an empty or mismatched spec ([99cac8e](https://github.com/maltesander/nifi-rust-client/commit/99cac8e838158bb36a9728c47e63395b65d64f62))
- **gen:** Print every response and preview GET requests in the CLI ([02b0354](https://github.com/maltesander/nifi-rust-client/commit/02b0354d7b633521dac6b3d5cb6b4d56dbab8c4b))
- **ctl:** Bind cached tokens to their server and user, check --wait early ([c0fb9b9](https://github.com/maltesander/nifi-rust-client/commit/c0fb9b95e284c348c1218e025a5fb3e63714ee33))
- **ctl:** Let --wait work with a body from stdin ([691495d](https://github.com/maltesander/nifi-rust-client/commit/691495d4203e23b04f5136e4ee95801601d9d320))
- **ctl:** Do not strand a stopped group in flow replace --stop-first ([441ba5c](https://github.com/maltesander/nifi-rust-client/commit/441ba5c4558228346273578ce2ee2fcdc7fda96d))
- **ctl:** Warn about exposed mTLS keys and redact secrets in Debug ([3e149a0](https://github.com/maltesander/nifi-rust-client/commit/3e149a059608ad77c7235539d9d6c451614cff30))
- **ctl:** List all supported NiFi versions in --version ([0db09bd](https://github.com/maltesander/nifi-rust-client/commit/0db09bdd7e860f000077b84eaa98768acea079d9))
- **ctl:** Add a hint for a failed password login ([4378a39](https://github.com/maltesander/nifi-rust-client/commit/4378a39973d591386d643926ee4102e64292ec42))
- **client:** Wait only for services of the requested group and its children ([e641851](https://github.com/maltesander/nifi-rust-client/commit/e6418518f290e10fbc64d725bb9c39d016268f8a))
- **client:** Repeat only requests that are safe to repeat ([3493860](https://github.com/maltesander/nifi-rust-client/commit/34938604812c31f0f7bc24f373cd9fe7aa652b2c))
- **client:** Reject . and .. as path parameters ([b8c51e0](https://github.com/maltesander/nifi-rust-client/commit/b8c51e04267f85968f30f1d013a960a4a279c19c))
- **client:** Correct log and Debug output ([dc0d9c6](https://github.com/maltesander/nifi-rust-client/commit/dc0d9c6595f815f2ad8649d77733c8a9e1186b37))
- **gen:** Send POST for dynamic endpoints that return text ([3195b7b](https://github.com/maltesander/nifi-rust-client/commit/3195b7be8cad59e2ad659b76d525cf3bf2bd5b73))
- **gen:** Choose the HTTP helper from one table in both modes ([d54a4ed](https://github.com/maltesander/nifi-rust-client/commit/d54a4edcaa71ecb57d4bd56395aec5350bb8ed2c))
- **gen:** Merge dynamic types newest first and omit unset envelopes ([198cb98](https://github.com/maltesander/nifi-rust-client/commit/198cb98b4ef34226f670e2dbf2f01d908d85b058))
- **gen:** Detect all signature changes and print usable override entries ([4d80231](https://github.com/maltesander/nifi-rust-client/commit/4d802313b6c02019e6394ce8c510d0ea97f638a4))
- **gen:** Panic on parameter and schema shapes that were guessed ([818ea83](https://github.com/maltesander/nifi-rust-client/commit/818ea83ddbccd0b27eb9ce0443598fdac3115612))
- **gen:** List the tags of enum params and enveloped types in the diff ([ac69f8e](https://github.com/maltesander/nifi-rust-client/commit/ac69f8e5dfe4e4589c78fc25595817f9875a519a))
- **gen:** Fail when an emitter produces invalid Rust ([9f68ca2](https://github.com/maltesander/nifi-rust-client/commit/9f68ca2577c8798926da8b8241851dec875801b6))
- **gen:** Build coverage test arguments in signature order ([d4ff33c](https://github.com/maltesander/nifi-rust-client/commit/d4ff33cbbb5ec6dff75d17e1989d32319d26080d))
- **client:** Do not follow redirects and limit what a bad server can do ([c7c9558](https://github.com/maltesander/nifi-rust-client/commit/c7c955880361a346187add4f9495a40e0f5e42d3))
- **ctl:** Harden config lookup, token cache and terminal output ([b8c2cd3](https://github.com/maltesander/nifi-rust-client/commit/b8c2cd3956bbdacd960da0177f25680a6d373830))
- **gen:** Refuse specs that could inject code and verify every download ([243146c](https://github.com/maltesander/nifi-rust-client/commit/243146c420df7ebddb01281901a3c0376936cd2d))
- **client:** Do not wait for invalid services on NiFi 2.6 ([5a3b85d](https://github.com/maltesander/nifi-rust-client/commit/5a3b85d3ddf66d291796d902cc8d41cd5543c70f))
- **client:** Satisfy clippy in dynamic mode ([1eaa437](https://github.com/maltesander/nifi-rust-client/commit/1eaa4379263a99c8c91fa8d3e88213f8f43ab689))

### Documentation

- **gen:** Move the coverage tables and fix generated wording ([6783219](https://github.com/maltesander/nifi-rust-client/commit/67832196e23a649ce259cb80e4c3fa13afff7959))
- Simplify the CLI and generator READMEs and AGENTS.md ([165fc0d](https://github.com/maltesander/nifi-rust-client/commit/165fc0d25df275d8e2c51883b0991b8b384f68c3))
- **ctl:** Match the README and help text to the new behaviour ([727552c](https://github.com/maltesander/nifi-rust-client/commit/727552c530ee7cd17e1d9ded8f34cb5876a985a0))
- **client:** Build the static examples for every NiFi version ([a7b893f](https://github.com/maltesander/nifi-rust-client/commit/a7b893fa54ce3ded6335a825024e7da90d107e49))
- **client:** Correct and shorten comments and rustdoc ([839362d](https://github.com/maltesander/nifi-rust-client/commit/839362d8e3e0faafb1853e224a87dc841d9f1868))
- **gen:** Rewrite comments that were hard to read or out of date ([a9fd2ae](https://github.com/maltesander/nifi-rust-client/commit/a9fd2aedc17b44517219f7e3d1802307eab8994f))
- Shorten AGENTS.md and match the READMEs to the merged behaviour ([3a9baed](https://github.com/maltesander/nifi-rust-client/commit/3a9baedc29c0933a6af32147699fd469afa1b818))
- Replace the changelogs of the single crates with one ([86e4ee9](https://github.com/maltesander/nifi-rust-client/commit/86e4ee96837213d7c248791c52f9da81c9edbe90))

## Older versions

Before 0.18.0, each crate had its own releases. See the
[GitHub releases](https://github.com/maltesander/nifi-rust-client/releases).
