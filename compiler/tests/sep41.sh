#!/usr/bin/env bash
# Check the two compilation modes against the same host semantics.
set -euo pipefail
cd "$(dirname "$0")/../.."
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
sdk=${SDK_TOOLCHAIN:-1.96.0}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for goal in cpu memory; do
    "$compiler" build examples/sep41/token.rt --optimize-for "$goal" \
        --profile sep41@0.5.2 --smt-dir "$work/$goal" -o "$work/$goal.wasm"
    "$compiler" verify "$work/$goal/spec.json" "$work/$goal.wasm"
done

# The token must exercise both code paths.
if cmp -s "$work/cpu.wasm" "$work/memory.wasm"; then
    echo 'Expected different SEP-41 code for the two compiler settings.' >&2
    exit 1
fi
SEP41_ARTIFACTS="$work" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target/host}" \
    cargo "+$sdk" test --locked --manifest-path compiler/tests/host/Cargo.toml \
    --test sep41 -- --ignored
