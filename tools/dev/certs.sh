#!/usr/bin/env bash
# Dev certificate for WebTransport (FATE-55, spec 07b §2): a self-signed
# ECDSA P-256 certificate for localhost, valid 14 days, the longest a
# browser accepts for `serverCertificateHashes`. Writes
# tools/dev/certs/{cert,key}.pem (git-ignored) and prints the SHA-256 the
# client pins. Rerun it when the certificate expires.
#
#   tools/dev/certs.sh
#   fate-dev-server --cert tools/dev/certs/cert.pem --key tools/dev/certs/key.pem
set -euo pipefail
dir="$(cd "$(dirname "$0")" && pwd)/certs"
mkdir -p "$dir"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
  -keyout "$dir/key.pem" -out "$dir/cert.pem" -days 14 -subj "/CN=localhost" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1,IP:::1" 2>/dev/null
echo "wrote $dir/cert.pem and $dir/key.pem (valid 14 days)"
printf 'SHA-256: '
openssl x509 -in "$dir/cert.pem" -outform der | openssl dgst -sha256 -binary | xxd -p -c 32 | sed 's/../&:/g; s/:$//'
