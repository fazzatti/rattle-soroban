#!/usr/bin/env bash
# Two verified compilations of one source against one locked Rust guest.
# Use only local host calls and unsigned transaction-plan tests.
set -euo pipefail
cd "$(dirname "$0")/../.."
example=examples/sep41
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
sdk=${SDK_TOOLCHAIN:-1.96.0}
export STELLAR_CLI=${STELLAR_CLI:-"$(command -v stellar)"}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Complete both proof runs before allocating any Rust build cache. This
# keeps the local prover VM and the SDK host compilation out of each
# other's peak disk use, including on a fresh checkout.
for goal in cpu memory; do
    out="$work/$goal"
    mkdir -p "$out/rust"
    "$compiler" build "$example/token.rt" --optimize-for "$goal" \
        --profile sep41@0.5.2 --smt-dir "$out/proof" -o "$out/rattle.wasm"
    "$compiler" verify "$out/proof/spec.json" "$out/rattle.wasm"
done

RUSTUP_TOOLCHAIN="$sdk" CARGO_TARGET_DIR="$work/reference" \
    CARGO_BUILD_RUSTFLAGS="-C link-arg=-zstack-size=32768" \
    "$STELLAR_CLI" --no-cache contract build --locked --optimize=true \
    --manifest-path "$example/rust/Cargo.toml" --out-dir "$work/rust"

for goal in cpu memory; do
    out="$work/$goal"
    cp "$work/rust/sep41_oz.wasm" "$out/rust/"
    python3 -B "$example/artifacts.py" --build "$goal" "$out"
    SEP41_ARTIFACTS="$out" CARGO_TARGET_DIR="$PWD/target/host" \
        cargo "+$sdk" test --locked --manifest-path compiler/tests/host/Cargo.toml \
        --test sep41 -- --ignored
done

# The checked token exercises the lazy memory plan. An accidental fallback
# to the default must be visible even if both variants pass the host tests.
if cmp -s "$work/cpu/rattle.wasm" "$work/memory/rattle.wasm"; then
    echo 'Expected different SEP-41 code for the two compiler settings.' >&2
    exit 1
fi
CARGO_TARGET_DIR="$work/client" cargo "+$sdk" test --locked --manifest-path "$example/testnet/Cargo.toml"
