#!/usr/bin/env bash
# Reference and direct guests use the same program. Add only effect and
# output shape rules, and check that those rules do not change any bytes.
set -euo pipefail
cd "$(dirname "$0")/../../.."
export LC_ALL=C
base=compiler/tests/conversion_methods
root=$PWD/target/conversion-methods
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
source compiler/tests/parity/resources/compiler.sh
mkdir -p "$root"
work=$(mktemp -d "$root/run.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work"/{rust,rattle}
export RUSTUP_TOOLCHAIN=${SDK_TOOLCHAIN:-1.96.0}
export CARGO_TARGET_DIR=${RATTLE_CONVERSION_CARGO_TARGET:-"$root/cargo"}
cli_version=$(stellar --version | awk 'NR == 1 { print $2 }')
test -n "$cli_version"
STELLAR_CLI_VERSION="$cli_version" cargo doc --locked --release --no-deps \
    --target wasm32v1-none --manifest-path compiler/tests/parity/Cargo.toml --package soroban-sdk
RATTLE_PARITY_DOCS="$CARGO_TARGET_DIR/wasm32v1-none/doc/soroban_sdk" \
    python3 -B "$base/test_traits.py"
RATTLE_PARITY_DOCS="$CARGO_TARGET_DIR/wasm32v1-none/doc/soroban_sdk" \
    python3 -B "$base/test_operations.py"
RATTLE_PARITY_DOCS="$CARGO_TARGET_DIR/wasm32v1-none/doc/soroban_sdk" \
    python3 -B "$base/test_debug_guests.py"
python3 -B "$base/generate.py" \
    "$CARGO_TARGET_DIR/wasm32v1-none/doc/soroban_sdk/trait.TryFromVal.html" "$work"

# Resolve only the generated workspace members before locking the build.
manifest="$work/source/Cargo.toml"
cargo metadata --manifest-path "$manifest" --format-version 1 --filter-platform wasm32v1-none >/dev/null
rattle_begin_reference "$work" "$manifest" "$cli_version"
stellar contract build --locked --optimize=true --manifest-path "$manifest" --out-dir "$work/rust"
"$compiler" migrate "$work/source" --out "$work/migrated"
python3 "$base/rules.py" "$work"
for contract in "$work"/annotated/*.rt; do
    name=${contract##*/}
    name=${name%.rt}
    reference="$work/rust/reference_$name.wasm"
    "$compiler" build-sdk "$manifest" --package "reference-$name" --unverified \
        --expect-spec "$reference" -o "$work/sdk.wasm"
    cmp "$reference" "$work/sdk.wasm"
    "$compiler" build "$work/migrated/reference-$name.rt" --unverified -o "$work/plain.wasm"
    "$compiler" build "$contract" --smt-dir "$work/proofs/$name" -o "$work/rattle/$name.wasm"
    cmp "$work/plain.wasm" "$work/rattle/$name.wasm"
    "$compiler" inspect-sdk "$work/rattle/$name.wasm" --expect-spec "$reference"
done

unset RATTLE_PARITY_OBSERVED
RATTLE_PARITY_ARTIFACTS="$work" CARGO_TARGET_DIR="$PWD/target/host" \
    cargo test --locked --manifest-path compiler/tests/host/Cargo.toml \
        --features conversion-methods --test parity -- --exact \
        conversion_methods::public_sdk_conversions_match_rust --nocapture
grep -q '^cv7,' "$work/conversions.csv"
grep -q '^cvt2,' "$work/conversions.csv"
grep -q '^cvop4,' "$work/conversions.csv"
grep -q '^cvfmt1,' "$work/conversions.csv"
(cd "$work" && shasum -a 256 rust/*.wasm rattle/*.wasm > sha256.txt)
rattle_record_compiler "$compiler" "$work"
for name in source migrated annotated rust rattle proofs inventory.tsv try-from-val.tsv traits.tsv trait-inventory.tsv operations.tsv operation-inventory.tsv formats.tsv conversions.tsv environment.tsv conversions.csv costs.csv sizes.csv sha256.txt compiler.sha256 build.json; do
    if [[ -e "$root/$name" || -L "$root/$name" ]]; then mv "$root/$name" "$work/previous-$name"; fi
    mv "$work/$name" "$root/$name"
done
echo "Conversion inventory, sources, modules, proofs and paired observations are in target/conversion-methods."
