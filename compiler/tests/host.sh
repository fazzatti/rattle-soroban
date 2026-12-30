#!/usr/bin/env bash
# Compare successful guest calls with the complete upstream production ABI.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/seen"
export RATTLE_HOST_COVERAGE="$work" LC_ALL=C
# An upgrade must begin with code emitted by the previous compiler.
if [[ -z ${RATTLE_PREVIOUS_WASM:-} ]]; then
    RATTLE_PREVIOUS_WASM="$PWD/compiler/tests/fixtures/upgrades"
    (cd "$RATTLE_PREVIOUS_WASM" && shasum -a 256 -c SHA256SUMS)
fi
export RATTLE_PREVIOUS_WASM
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target/host}" cargo test --locked --no-fail-fast --features upgrades \
    --manifest-path compiler/tests/host/Cargo.toml

sort -u "$work/expected" > "$work/catalog"
for path in "$work"/seen/*; do
    printf '%s\n' "${path##*/}"
done | sort -u > "$work/observed"
if ! diff -u "$work/catalog" "$work/observed"; then
    echo 'Host operation coverage is incomplete. Check the protocol tests above.' >&2
    exit 1
fi
count=$(awk 'END {print NR}' "$work/catalog")
test "$count" -gt 0
printf '\nStellar host operations exercised: %s/%s\n' "$count" "$count"
