#!/usr/bin/env bash
# Compile the guests with two independent toolchains. Never use a cached
# witness from another run as evidence that an SDK method was exercised.
set -euo pipefail
cd "$(dirname "$0")/../../.."
export LC_ALL=C
base=compiler/tests/parity
out=$PWD/target/parity
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
source compiler/tests/parity/resources/compiler.sh
if [[ -n ${SDK_TOOLCHAIN:-} ]]; then
    export RUSTUP_TOOLCHAIN="$SDK_TOOLCHAIN"
fi
command -v stellar >/dev/null || { echo "Install Stellar CLI to build the Rust reference guests." >&2; exit 1; }
python3 compiler/tests/integer_methods/inventory.py "$base/core.tsv" --core
python3 compiler/tests/integer_methods/inventory.py "$base/alloc.tsv" --alloc
mkdir -p "$out"
run=$(mktemp -d "$out/run.XXXXXXXX")
trap 'rm -rf "$run"' EXIT
mkdir -p "$run"/{rust,sdk,rattle,observed,migrated/rattle,migrated/observed}
rattle_begin_reference "$run" "$base/Cargo.toml"
"$compiler" migrate "$base" --out "$run/migrated/source"
host=compiler/tests/host
suite=(cargo test --locked --manifest-path "$host/Cargo.toml" --features parity --test parity)
unset RATTLE_PARITY_REPORT
# Compare both source trees as soon as the migration is available.
# Syntax drift can be diagnosed before compiling any Rust guest.
for path in "$run" "$run/migrated"; do
    CARGO_TARGET_DIR="$PWD/target/host" RATTLE_PARITY_ARTIFACTS="$path" \
        "${suite[@]}" -- --exact catalog::executable_sources_match
done
# Collect resolved receivers for this run only. A shared Cargo cache can
# skip rustc, which would leave the comparison dependent on stale MIR.
export RATTLE_PARITY_MIR="$run/mir"
mkdir "$RATTLE_PARITY_MIR"
RUSTC_WORKSPACE_WRAPPER="$PWD/$base/emit-mir.sh" \
    CARGO_TARGET_DIR="$run/cargo" stellar contract build --locked --optimize=true \
    --manifest-path "$base/Cargo.toml" --out-dir "$run/rust"
# Compile every package through the explicit SDK path too. The reference
# uses a workspace build, while the tested CLI selects a single package.
for src in "$base"/*/contract.rt; do
    pair=${src%/*}
    name=${pair##*/}
    CARGO_TARGET_DIR="$run/cargo" "$compiler" build-sdk "$base/Cargo.toml" \
        --package "reference-$name" --unverified --expect-spec "$run/rust/reference_$name.wasm" \
        -o "$run/sdk/reference_$name.wasm"
    cmp "$run/rust/reference_$name.wasm" "$run/sdk/reference_$name.wasm"
done
# Build a second inventory from the public Wasm API, after macro expansion.
# Use the same locked SDK and target. An old rustdoc tree cannot add methods.
STELLAR_CLI_VERSION="$rattle_stellar_version" CARGO_TARGET_DIR="$run/cargo" \
    cargo doc --locked --release --no-deps --target wasm32v1-none \
    --manifest-path "$base/Cargo.toml" --package soroban-sdk
export RATTLE_PARITY_DOCS="$run/cargo/wasm32v1-none/doc/soroban_sdk"
export CARGO_TARGET_DIR="$PWD/target/host"

# Use the private cache in compact mode to release guest build products
# before running the Linux compatibility layer and building host binaries.
guest_target=$out/cargo
if [[ ${RATTLE_PARITY_COMPACT:-0} == 1 ]]; then guest_target=$run/cargo; fi
# Build complete Rust SDK crates. The reference build never sees Rattle
# sources. Migrate those exact crates as a second independent comparison.
"$compiler" migrate "$host" --out "$run/migrated/source/apps"

while read -r name src; do
    CARGO_TARGET_DIR="$guest_target" stellar contract build --locked --optimize=true \
        --package "example-$name" --manifest-path "$host/Cargo.toml" --out-dir "$run/rust"
    CARGO_TARGET_DIR="$guest_target" "$compiler" build-sdk "$host/Cargo.toml" \
        --package "example-$name" --unverified --expect-spec "$run/rust/example_$name.wasm" \
        -o "$run/sdk/example_$name.wasm"
    cmp "$run/rust/example_$name.wasm" "$run/sdk/example_$name.wasm"
done < "$host/public.tsv"
rattle_build_delegate "$guest_target" "$run"
cp -R "$run/support" "$run/migrated/"
if [[ ${RATTLE_PARITY_COMPACT:-0} == 1 ]]; then
    mv "$RATTLE_PARITY_DOCS" "$run/docs"
    export RATTLE_PARITY_DOCS="$run/docs"
    # This cache lives under the mktemp directory removed on EXIT.
    rm -rf "$run/cargo"
fi
# Check the SDK inventory once the fresh rustdoc and MIR are complete.
RATTLE_PARITY_ARTIFACTS="$run" "${suite[@]}" -- --exact catalog::typed_witnesses_match

verified_guest() {
    local src=$1 name=$2 migrated=$3
    "$compiler" build "$src" --smt-dir "$run/proofs/$name" -o "$run/rattle/$name.wasm"
    "$compiler" build "$src" --unverified -o "$run/plain.wasm"
    cmp "$run/plain.wasm" "$run/rattle/$name.wasm"
    # Record both inputs for package replay. Migrated contracts may still
    # need human specifications. The host checks their executable output.
    "$compiler" build "$run/migrated/source/$migrated" --unverified \
        -o "$run/migrated/rattle/$name.wasm"
    local reference=$run/rust/reference_$name.wasm
    if [[ $name == example_* ]]; then reference=$run/rust/$name.wasm; fi
    "$compiler" inspect-sdk "$run/rattle/$name.wasm" --expect-spec "$reference"
    "$compiler" inspect-sdk "$run/migrated/rattle/$name.wasm" --expect-spec "$reference"
    printf '%s\t%s\t%s\n' "$name" "$src" "$migrated" >> "$run/pairs.tsv"
}

for src in "$base"/*/contract.rt; do
    pair=${src%/*}
    name=${pair##*/}
    test -s "$run/rust/reference_$name.wasm"
    verified_guest "$src" "$name" "reference-$name.rt"
done

while read -r name src; do
    verified_guest "$src" "example_$name" "apps/example-$name.rt"
done < "$host/public.tsv"
cp -R "$run/rust" "$run/migrated/"
# Collect diagnostics from both sets of guests on the same build.
# An incomplete set can never be reported or installed as a result.
failed=0
for path in "$run" "$run/migrated"; do
    export RATTLE_PARITY_ARTIFACTS=$path
    export RATTLE_PARITY_OBSERVED="$path/observed"
    if ! RATTLE_PARITY_INPUTS="$path" "${suite[@]}" ||
        ! RATTLE_PARITY_REPORT="$path/observed" "${suite[@]}" -- --exact catalog::every_core_sdk_method_is_accounted_for --nocapture; then
        echo "Guest checks failed in $path" >&2
        failed=1
        continue
    fi
    # Select the least request digest for each (contract, method) before
    # looking at any resource figures or querying the network.
    LC_ALL=C sort "$path/candidates.tsv" |
        awk -F '\t' '!seen[$1 SUBSEP $2]++' > "$path/rpc-inputs.tsv"
    test -s "$path/rpc-inputs.tsv"
    (cd "$path/support" && shasum -a 256 -c sha256.txt)
    (cd "$path" && shasum -a 256 rust/*.wasm rattle/*.wasm > sha256.txt)
done
if (( failed )); then exit 1; fi
rattle_record_compiler "$compiler" "$run"
cp "$run/compiler.sha256" "$run/build.json" "$run/migrated/"
# Migrated contracts can lack annotations that affect their size and cost.
# They must still exercise the same calls, results and rejection checks.
cmp "$run/public.txt" "$run/migrated/public.txt"
cmp "$run/core.tsv" "$run/migrated/core.tsv"
cmp "$run/alloc.tsv" "$run/migrated/alloc.tsv"
cmp "$run/surface.tsv" "$run/migrated/surface.tsv"
cmp "$run/trait-methods.tsv" "$run/migrated/trait-methods.tsv"
cmp "$run/sdk-types.tsv" "$run/migrated/sdk-types.tsv"
cmp "$run/legacy.tsv" "$run/migrated/legacy.tsv"
cmp "$run/legacy-surface.tsv" "$run/migrated/legacy-surface.tsv"
cmp "$run/arguments.csv" "$run/migrated/arguments.csv"
cmp "$run/rpc-inputs.tsv" "$run/migrated/rpc-inputs.tsv"
# Keep only the selected inputs with each result.
mv "$run/migrated/candidates.tsv" "$run/migrated-candidates.tsv"
cmp "$run/shapes.csv" "$run/migrated/shapes.csv"
cut -d, -f1-7 "$run/invocations.csv" > "$run/outcomes"
cut -d, -f1-7 "$run/migrated/invocations.csv" > "$run/migrated-outcomes"
cmp "$run/outcomes" "$run/migrated-outcomes"

# Publish a complete set, including proofs, only after both gates succeeded.
for entry in rust sdk rattle support migrated proofs mir pairs.tsv catalog.txt public.txt core.tsv alloc.tsv surface.tsv trait-methods.tsv sdk-types.tsv legacy.tsv legacy-surface.tsv sizes.csv arguments.csv shapes.csv invocations.csv subcalls.csv costs.csv rpc-inputs.tsv sha256.txt compiler.sha256 build.json; do
    dest=$out/$entry
    if [[ -e $dest || -L $dest ]]; then mv "$dest" "$run/previous-$entry"; fi
    mv "$run/$entry" "$dest"
done
echo "Wasm, proofs and invocation measurements are in target/parity."
