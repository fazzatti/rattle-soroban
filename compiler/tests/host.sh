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
# Each independent guest uses the same source as the direct compiler.
# Borrow the pinned SDK and release profile in an isolated package.
failed_guests=0
build_host_guest() {
    local package=$1 source_file=$2 guest="$work/$1"
    mkdir -p "$guest/src"
    cp "$source_file" "$guest/src/lib.rs"
    cp compiler/tests/host/Cargo.lock "$guest/Cargo.lock"
    cat > "$guest/Cargo.toml" <<TOML
[workspace]
resolver = "2"

[package]
name = "$package"
version = "0.1.0"
edition = "2021"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
TOML
    sed -n '/^soroban-sdk = "=/p; /^\[profile.release\]/,$p' compiler/tests/host/Cargo.toml >> "$guest/Cargo.toml"
    local wasm="$guest/wasm/${package//-/_}.wasm"
    if cargo metadata --manifest-path "$guest/Cargo.toml" --format-version 1 --filter-platform wasm32v1-none > /dev/null &&
        CARGO_TARGET_DIR="$PWD/target/stellar/cargo" stellar contract build --locked --optimize=true \
            --manifest-path "$guest/Cargo.toml" --out-dir "$guest/wasm" &&
        test -s "$wasm"; then
        export "$3=$wasm"
        printf '%s\n' "$package" >> "$work/guests"
    else
        # Keep collecting errors, but never report a successful comparison
        # with a missing guest or an inherited path from an earlier build.
        unset "$3"
        failed_guests=$((failed_guests + 1))
        echo "Failed to build the independent $package guest." >&2
    fi
}

if [[ ${RATTLE_STORAGE_ORDER:-0} == 1 ]]; then
    # Absolute handles in native Rust cannot model guest allocation order.
    build_host_guest storage-order compiler/tests/host/tests/values/wire/storage_order.rs RATTLE_STORAGE_ORDER_WASM
    build_host_guest quantity examples/quantity/lib.rs RATTLE_QUANTITY_WASM
    build_host_guest roster examples/roster/lib.rs RATTLE_ROSTER_WASM
    build_host_guest page-gateway compiler/tests/host/tests/fallible/page_gateway.rs RATTLE_PAGE_GATEWAY_WASM
    build_host_guest private-inputs compiler/tests/host/tests/values/wire/private_inputs.rs RATTLE_PRIVATE_INPUTS_WASM
    build_host_guest owned-handles compiler/tests/host/tests/values/wire/owned_handles.rs RATTLE_OWNED_HANDLES_WASM
    build_host_guest argument-markers compiler/tests/host/tests/values/wire/argument_markers.rs RATTLE_ARGUMENT_MARKERS_WASM
    build_host_guest deployment-inputs compiler/tests/host/tests/values/wire/deployment_inputs.rs RATTLE_DEPLOYMENT_INPUTS_WASM
    build_host_guest constructor-thirteen compiler/tests/host/tests/values/wire/constructor_thirteen.rs RATTLE_CONSTRUCTOR_THIRTEEN_WASM
    build_host_guest extension-methods compiler/tests/host/tests/values/wire/extension_methods.rs RATTLE_EXTENSION_METHODS_WASM
    build_host_guest prng-local compiler/tests/host/tests/values/wire/prng_local.rs RATTLE_PRNG_LOCAL_WASM
    build_host_guest generic-codecs compiler/tests/host/tests/values/wire/generic_codecs.rs RATTLE_GENERIC_CODECS_WASM
fi
CARGO_TARGET_DIR="$PWD/target/host" cargo test --locked --no-fail-fast --features upgrades \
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
if [[ $failed_guests != 0 ]]; then
    echo "$failed_guests independent Rust guest builds failed." >&2
    exit 1
fi
if [[ ${RATTLE_STORAGE_ORDER:-0} == 1 ]]; then
    cmp "$work/guests" "$work/compared"
    printf 'Independent SDK specifications matched: %s\n' "$(awk 'END {print NR}' "$work/compared")"
fi
