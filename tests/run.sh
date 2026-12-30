#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
COMPOSE_FILE="$SCRIPT_DIR/docker-compose.yml"
CERTS_DIR="$SCRIPT_DIR/scripts/certs"
NIFI_URL="${NIFI_URL:-https://localhost:8443}"
NIFI_USERNAME="${NIFI_USERNAME:-admin}"
NIFI_PASSWORD="${NIFI_PASSWORD:-adminpassword123}"
# Default version is read from the docker-compose.yml default tag, which is kept
# in sync by `cargo run -p nifi-openapi-gen`. Override with --nifi-version=x.y.z.
NIFI_VERSION="${NIFI_VERSION:-$(grep -oP '(?<=NIFI_IMAGE_TAG:-)[0-9.]+(?=\})' "$COMPOSE_FILE")}"
SKIP_CLEANUP=false

for arg in "$@"; do
    case "$arg" in
        --skip-cleanup) SKIP_CLEANUP=true ;;
        --nifi-version=*) NIFI_VERSION="${arg#--nifi-version=}" ;;
        --nifi-version) echo "Error: --nifi-version requires a value (e.g. --nifi-version=2.7.2)" >&2; exit 1 ;;
        --help|-h)
            echo "Usage: $0 [--nifi-version=X.Y.Z] [--skip-cleanup]"
            echo ""
            echo "Starts NiFi in Docker, runs the client and nifictl tests, and stops NiFi."
            echo ""
            echo "Options:"
            echo "  --nifi-version=X.Y.Z  NiFi version to test (default: $NIFI_VERSION)"
            echo "  --skip-cleanup        Leave NiFi running after the tests"
            exit 0
            ;;
        *) echo "Error: unknown argument: $arg (see --help)" >&2; exit 1 ;;
    esac
done

NIFI_IMAGE_TAG="$NIFI_VERSION"

cleanup() {
    if [[ "$SKIP_CLEANUP" == "false" ]]; then
        echo ""
        echo "--- Stopping NiFi..."
        docker compose -f "$COMPOSE_FILE" down
    else
        echo ""
        echo "--- Skipping cleanup (--skip-cleanup). NiFi is still running."
        echo "    Stop manually: docker compose -f $COMPOSE_FILE down"
    fi
}
trap cleanup EXIT

# ── Helpers ──────────────────────────────────────────────────────────────────

start_nifi() {
    local label="${1:-}"
    echo ""
    echo "=== Starting NiFi $NIFI_VERSION${label:+ ($label)} ==="
    NIFI_IMAGE_TAG="$NIFI_IMAGE_TAG" docker compose -f "$COMPOSE_FILE" up -d

    echo "    Waiting for NiFi to be ready..."
    local max_wait=180 waited=0
    until docker compose -f "$COMPOSE_FILE" exec -T nifi \
            grep -q 'Started Server on https://' /opt/nifi/nifi-current/logs/nifi-app.log 2>/dev/null; do
        if [[ $waited -ge $max_wait ]]; then
            echo "    ERROR: NiFi did not become ready within ${max_wait}s"
            exit 1
        fi
        sleep 5
        waited=$((waited + 5))
        printf "    ... %ds\r" "$waited"
    done
    echo "    NiFi ready after ${waited}s.                "

    echo "    Bootstrapping authorization policies..."
    NIFI_URL="$NIFI_URL" NIFI_USERNAME="$NIFI_USERNAME" NIFI_PASSWORD="$NIFI_PASSWORD" \
        "$SCRIPT_DIR/scripts/bootstrap-policies.sh"

    # Clear cached tokens from any previous NiFi instance.
    rm -f /tmp/nifi_test_token_*
}

stop_nifi() {
    echo ""
    echo "--- Tearing down NiFi..."
    docker compose -f "$COMPOSE_FILE" down
}

# Runs the given test files.
run_tests() {
    local targets=()
    for name in "$@"; do
        targets+=(--test "$name")
    done
    echo ""
    echo "--- Running $# test files..."
    NIFI_URL="$NIFI_URL" \
    NIFI_USERNAME="$NIFI_USERNAME" \
    NIFI_PASSWORD="$NIFI_PASSWORD" \
    NIFI_CA_CERT_PATH="$CERTS_DIR/ca.crt" \
        cargo test -p nifi-integration-tests "${targets[@]}" -- --ignored --nocapture
}

check_nifictl() {
    echo ""
    echo "--- Checking nifictl..."
    cargo build -p nifictl
    local target_dir
    target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
    env -u NIFI_USERNAME -u NIFI_PASSWORD NIFI_URL="$NIFI_URL" \
        python3 "$SCRIPT_DIR/scripts/check-nifictl.py" "$target_dir/debug/nifictl" "$NIFI_VERSION"
}

# ── Certificates ─────────────────────────────────────────────────────────────

# Reuse the certificates only if they are complete and valid for another day.
if [[ -f "$CERTS_DIR/keystore.p12" && -f "$CERTS_DIR/truststore.p12" ]] &&
        openssl x509 -checkend 86400 -noout -in "$CERTS_DIR/server.crt" >/dev/null 2>&1; then
    echo "--- Reusing existing certificates in tests/scripts/certs/"
else
    "$SCRIPT_DIR/scripts/generate-certs.sh"
fi

# ── Phase 1: All tests except those for the version differences ──────────────

general_tests=()
for file in "$SCRIPT_DIR"/tests/*.rs; do
    name="$(basename "$file" .rs)"
    case "$name" in
        helpers | version_differences) ;;
        *) general_tests+=("$name") ;;
    esac
done
start_nifi "general tests"
run_tests "${general_tests[@]}"

# ── Phase 2: Version differences and nifictl on a fresh NiFi ─────────────────
# The provenance events of phase 1 would get in the way.

stop_nifi
start_nifi "version differences"
run_tests version_differences
check_nifictl

echo ""
echo "=== All NiFi $NIFI_VERSION tests passed. ==="
