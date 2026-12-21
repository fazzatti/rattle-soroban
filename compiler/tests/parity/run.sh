#!/usr/bin/env bash
# Compile the guests with two independent toolchains. Never use a cached
# witness from another run as evidence that an SDK method was exercised.
set -euo pipefail
cd "$(dirname "$0")/../../.."
export LC_ALL=C
base=compiler/tests/parity
out=$PWD/target/parity
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
if [[ -n ${SDK_TOOLCHAIN:-} ]]; then
    export RUSTUP_TOOLCHAIN="$SDK_TOOLCHAIN"
fi
command -v stellar >/dev/null || { echo "Install Stellar CLI to build the Rust reference guests." >&2; exit 1; }
mkdir -p "$out"
run=$(mktemp -d "$out/run.XXXXXXXX")
trap 'rm -rf "$run"' EXIT
mkdir -p "$run"/{rust,rattle,observed,migrated/rattle,migrated/observed}
"$compiler" migrate "$base" --out "$run/migrated/source"
# Collect resolved receivers for this run only. A shared Cargo cache can
# skip rustc, which would leave the comparison dependent on stale MIR.
export RATTLE_PARITY_MIR="$run/mir"
mkdir "$RATTLE_PARITY_MIR"
RUSTC_WORKSPACE_WRAPPER="$PWD/$base/emit-mir.sh" \
    CARGO_TARGET_DIR="$run/cargo" stellar contract build --locked \
    --manifest-path "$base/Cargo.toml" --out-dir "$run/rust"
# Build a second inventory from the public Wasm API, after macro expansion.
# Use the same locked SDK and target. An old rustdoc tree cannot add methods.
cli_version=$(stellar --version | awk 'NR == 1 { print $2 }')
test -n "$cli_version"
STELLAR_CLI_VERSION="$cli_version" CARGO_TARGET_DIR="$run/cargo" \
    cargo doc --locked --release --no-deps --target wasm32v1-none \
    --manifest-path "$base/Cargo.toml" --package soroban-sdk
export RATTLE_PARITY_DOCS="$run/cargo/wasm32v1-none/doc/soroban_sdk"
host=compiler/tests/host
export CARGO_TARGET_DIR="$PWD/target/host"
suite=(cargo test --locked --manifest-path "$host/Cargo.toml" --features parity --test parity)
unset RATTLE_PARITY_REPORT
# Catch a drifted fixture or a stale SDK witness before running the prover.
RATTLE_PARITY_ARTIFACTS="$run" "${suite[@]}" -- --exact \
    catalog::executable_sources_match catalog::typed_witnesses_match
RATTLE_PARITY_ARTIFACTS="$run/migrated" "${suite[@]}" -- --exact catalog::executable_sources_match

verified_guest() {
    local src=$1 name=$2 migrated=$3
    "$compiler" build "$src" --smt-dir "$run/proofs/$name" -o "$run/rattle/$name.wasm"
    "$compiler" build "$src" --unverified -o "$run/plain.wasm"
    cmp "$run/plain.wasm" "$run/rattle/$name.wasm"
    # Record both inputs for package replay. Migrated contracts may still
    # need human specifications. The host checks their executable output.
    "$compiler" build "$run/migrated/source/$migrated" --unverified \
        -o "$run/migrated/rattle/$name.wasm"
    printf '%s\t%s\t%s\n' "$name" "$src" "$migrated" >> "$run/pairs.tsv"
}

for src in "$base"/*/contract.rt; do
    pair=${src%/*}
    name=${pair##*/}
    test -s "$run/rust/reference_$name.wasm"
    verified_guest "$src" "$name" "reference-$name.rt"
done

# Build complete Rust SDK crates. The reference build never sees Rattle
# sources. Migrate those exact crates as a second independent comparison.
"$compiler" migrate "$host" --out "$run/migrated/source/apps"

while read -r name src; do
    CARGO_TARGET_DIR="$out/cargo" stellar contract build --locked \
        --package "example-$name" --manifest-path "$host/Cargo.toml" --out-dir "$run/rust"
    test -s "$run/rust/example_$name.wasm"
    verified_guest "$src" "example_$name" "apps/example-$name.rt"
done < "$host/public.tsv"
cp -R "$run/rust" "$run/migrated/"
for path in "$run" "$run/migrated"; do
    export RATTLE_PARITY_ARTIFACTS=$path
    export RATTLE_PARITY_OBSERVED="$path/observed"
    "${suite[@]}"
    RATTLE_PARITY_REPORT="$path/observed" "${suite[@]}" -- --exact catalog::every_core_sdk_method_is_accounted_for --nocapture
    (cd "$path" && shasum -a 256 rust/*.wasm rattle/*.wasm > sha256.txt)
done
# Migrated contracts can lack annotations that affect their size and cost.
# They must still exercise the same calls, results and rejection checks.
cmp "$run/public.txt" "$run/migrated/public.txt"
cmp "$run/arguments.csv" "$run/migrated/arguments.csv"
cmp "$run/shapes.csv" "$run/migrated/shapes.csv"
cut -d, -f1-3 "$run/invocations.csv" > "$run/outcomes"
cut -d, -f1-3 "$run/migrated/invocations.csv" > "$run/migrated-outcomes"
cmp "$run/outcomes" "$run/migrated-outcomes"

# Publish a complete set, including proofs, only after both gates succeeded.
for entry in rust rattle migrated proofs mir pairs.tsv catalog.txt public.txt sizes.csv arguments.csv shapes.csv invocations.csv sha256.txt; do
    dest=$out/$entry
    if [[ -e $dest || -L $dest ]]; then mv "$dest" "$run/previous-$entry"; fi
    mv "$run/$entry" "$dest"
done
echo "Wasm, proofs and invocation measurements are in target/parity."
