#!/usr/bin/env bash
# Compare all safe stable inherent methods of Soroban's primitive integers
# against the installed Rust docs and actual optimized Rust Wasm.
set -euo pipefail
cd "$(dirname "$0")/../../.."
export LC_ALL=C
root="$PWD/target/integer-methods"
mkdir -p "$root"
work=$(mktemp -d "$root/run.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
source_dir="$work/source"
mkdir -p "$source_dir" "$work/rust" "$work/rattle"
cargo test --locked --test typed -- conversions::
RATTLE_INTEGER_SOURCES="$source_dir" cargo test --locked --test integer_methods
cp "$source_dir/cases.tsv" "$work/cases.tsv"
export RUSTUP_TOOLCHAIN="${SDK_TOOLCHAIN:-1.96.0}"
# The conversion matrix checks positive and absent impls and exact
# associated error types where rustc resolves the 32-bit guest ABI.
rustc --edition=2021 --target=wasm32v1-none --crate-type=lib --emit=metadata \
    -o "$work/conversions.rmeta" compiler/tests/typed/conversions/probe.rs
python3 compiler/tests/integer_methods/inventory.py "$work/cases.tsv"
# The reference Cargo.lock is a copy of the workspace lock. Resolve the new
# local members before the locked build, retaining the same release profile.
manifest="$source_dir/Cargo.toml"
cargo metadata --manifest-path "$manifest" --format-version 1 --filter-platform wasm32v1-none > /dev/null
compiler="${RATTLE:-$PWD/target/debug/rattle-soroban}"
source compiler/tests/parity/resources/compiler.sh
rattle_begin_reference "$work" "$manifest"
CARGO_TARGET_DIR="${RATTLE_INTEGER_CARGO_TARGET:-$root/cargo}" \
    stellar contract build --optimize=true --locked --manifest-path "$manifest" --out-dir "$work/rust"
"$compiler" migrate "$source_dir" --out "$work/migrated"
for ty in i8 u8 i16 u16 isize usize i32 u32 i64 u64 i128 u128; do
    reference="$work/rust/reference_int_$ty.wasm"
    CARGO_TARGET_DIR="${RATTLE_INTEGER_CARGO_TARGET:-$root/cargo}" \
        "$compiler" build-sdk "$manifest" --package "reference-int-$ty" --unverified \
        --expect-spec "$reference" -o "$work/sdk.wasm"
    cmp "$reference" "$work/sdk.wasm"
    "$compiler" build "$source_dir/$ty/contract.rt" --smt-dir "$work/proofs/$ty" -o "$work/rattle/int_$ty.wasm"
    "$compiler" build "$work/migrated/reference-int-$ty.rt" --unverified -o "$work/plain.wasm"
    cmp "$work/plain.wasm" "$work/rattle/int_$ty.wasm"
    "$compiler" inspect-sdk "$work/plain.wasm" --expect-spec "$reference"
done
unset RATTLE_PARITY_OBSERVED
export RATTLE_PARITY_ARTIFACTS="$work"
CARGO_TARGET_DIR="$PWD/target/host" cargo test --locked --manifest-path compiler/tests/host/Cargo.toml \
    --features integer-methods --test parity -- --exact integer_methods::all_safe_stable_methods_match_their_rust_guest --nocapture
(cd "$work" && shasum -a 256 rust/*.wasm rattle/*.wasm > sha256.txt)
rattle_record_compiler "$compiler" "$work"
for name in source migrated rust rattle proofs cases.tsv integers.csv costs.csv sizes.csv sha256.txt compiler.sha256 build.json; do
    if [[ -e "$root/$name" || -L "$root/$name" ]]; then mv "$root/$name" "$work/previous-$name"; fi
    mv "$work/$name" "$root/$name"
done
echo "Wasm, proof bundles, generated sources and paired observations are in target/integer-methods."
