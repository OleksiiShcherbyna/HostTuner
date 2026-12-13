#!/usr/bin/env bash
# Signs dist/SHA256SUMS with an SSH key (ssh-keygen -Y sign) and checks the result. Publishes nothing.
#   tests/sign.sh sign   ~/.ssh/release_ed25519      -> dist/SHA256SUMS.sig
#   tests/sign.sh verify ~/.ssh/release_ed25519.pub  -> checks dist/SHA256SUMS.sig and the hashes
# The private key stays with the maintainer; only the public key and the .sig file are shared.
set -euo pipefail
cd "$(dirname "$0")/.."
mode=${1:-}; key=${2:-}
[[ -n $mode && -n $key ]] || { echo "usage: $0 sign PRIVATE_KEY | verify PUBLIC_KEY"; exit 2; }
ns=tunewright-release
case $mode in
  sign)
    [[ -f dist/SHA256SUMS ]] || { echo "run tests/release.sh first"; exit 1; }
    rm -f dist/SHA256SUMS.sig
    ssh-keygen -Y sign -f "$key" -n "$ns" dist/SHA256SUMS
    echo "wrote dist/SHA256SUMS.sig"
    ;;
  verify)
    pub=$(cut -d' ' -f1,2 "$key")
    allowed=$(mktemp); trap 'rm -f "$allowed"' EXIT
    echo "release@tunewright $pub" >"$allowed"
    ssh-keygen -Y verify -f "$allowed" -I release@tunewright -n "$ns" -s dist/SHA256SUMS.sig <dist/SHA256SUMS
    (cd dist && sha256sum -c SHA256SUMS)
    ;;
  *) echo "unknown mode $mode"; exit 2 ;;
esac
