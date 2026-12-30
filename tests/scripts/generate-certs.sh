#!/usr/bin/env bash
# Generates a CA + server certificate pair, a PKCS12 keystore and truststore for NiFi.
# Output is written to tests/scripts/certs/ which is gitignored.
# run.sh calls this when the certificates are missing, incomplete or about to expire.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CERTS_DIR="$SCRIPT_DIR/certs"

for tool in openssl keytool; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "ERROR: $tool is required to generate the test certificates." >&2
        exit 1
    fi
done

# Run a command quietly, but show its output if it fails.
quiet() {
    local output
    if ! output=$("$@" 2>&1); then
        echo "ERROR: '$1' failed:" >&2
        echo "$output" >&2
        exit 1
    fi
}

mkdir -p "$CERTS_DIR"
# keytool refuses to import into an existing truststore, so start clean.
rm -f "$CERTS_DIR/keystore.p12" "$CERTS_DIR/truststore.p12"

# CA. It needs CA:true so that rustls accepts it as a trust anchor
quiet openssl req -x509 -newkey rsa:2048 -keyout "$CERTS_DIR/ca.key" \
    -out "$CERTS_DIR/ca.crt" -days 365 -nodes \
    -subj "/CN=NiFi Test CA" \
    -addext "basicConstraints=critical,CA:true,pathlen:0" \
    -addext "keyUsage=critical,keyCertSign,cRLSign"

# Server key + CSR
quiet openssl req -newkey rsa:2048 -keyout "$CERTS_DIR/server.key" \
    -out "$CERTS_DIR/server.csr" -nodes \
    -subj "/CN=localhost"

# Server cert signed by the CA. It is a leaf cert, not a CA.
quiet openssl x509 -req -in "$CERTS_DIR/server.csr" \
    -CA "$CERTS_DIR/ca.crt" -CAkey "$CERTS_DIR/ca.key" \
    -CAcreateserial -out "$CERTS_DIR/server.crt" -days 365 \
    -extfile <(printf "basicConstraints=critical,CA:false\nsubjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth")

# PKCS12 keystore for NiFi (server cert + CA chain)
quiet openssl pkcs12 -export \
    -in "$CERTS_DIR/server.crt" \
    -inkey "$CERTS_DIR/server.key" \
    -certfile "$CERTS_DIR/ca.crt" \
    -out "$CERTS_DIR/keystore.p12" \
    -passout pass:testpassword \
    -name nifi-key

# PKCS12 truststore for NiFi (CA cert only)
quiet keytool -importcert \
    -file "$CERTS_DIR/ca.crt" \
    -keystore "$CERTS_DIR/truststore.p12" \
    -storetype PKCS12 \
    -storepass testpassword \
    -alias ca \
    -noprompt

echo "--- Certificates generated in $CERTS_DIR"
