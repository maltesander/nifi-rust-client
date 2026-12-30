#!/usr/bin/env bash
# Write a CycloneDX SBOM for each published crate into <out-dir>.
# Needs cargo-cyclonedx: cargo install cargo-cyclonedx --locked
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "Usage: $0 <out-dir>" >&2
    exit 1
fi
mkdir -p "$1"
out_dir="$(cd "$1" && pwd)"
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# One run writes <crate>.cdx.json next to the Cargo.toml of every workspace member.
cargo cyclonedx --format json --spec-version 1.5 --all --target all
for crate in nifi-openapi-gen nifi-rust-client nifictl; do
    mv "crates/$crate/$crate.cdx.json" "$out_dir/"
done
rm -f tests/nifi-integration-tests.cdx.json
