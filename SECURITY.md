# Security policy

## Reporting a vulnerability

Please do not open a public issue for a security problem. Send an email to
<contact@maltesander.com> with:

- the affected crate and version,
- what an attacker could do,
- steps to reproduce it, if you have them.

This is a hobby project maintained in spare time, so there is no guaranteed response
time. You will get an answer as soon as possible, and credit in the release notes if you
want it.

## Supported versions

Only the latest release gets security fixes. `nifi-openapi-gen`, `nifi-rust-client` and
`nifictl` are released together and share one version.

## What the project does

- CI checks all dependencies against the [RustSec advisory database](https://rustsec.org)
  on every change and once a week.
- Each GitHub release includes a [CycloneDX](https://cyclonedx.org) SBOM
  (`<crate>.cdx.json`) for every crate.

The SBOMs list the dependency versions from this repository's `Cargo.lock`. If you use the
client as a library, your own `Cargo.lock` decides which versions you get.
