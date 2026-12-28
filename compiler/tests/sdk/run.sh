#!/usr/bin/env bash
# Exercise a real workspace, a path dependency and two different Cargo
# feature selections. Compare both to the verified guest and to their
# separately migrated source. The latter carries no user specifications.
set -euo pipefail
cd "$(dirname "$0")/../../.."
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
source compiler/tests/parity/resources/compiler.sh
base="$PWD/examples/pace"
manifest="$base/rust/Cargo.toml"
out="$base/out"
mkdir -p "$out"
run=$(mktemp -d "$out/test.XXXXXXXX")
trap 'rm -rf "$run"' EXIT
mkdir "$run/observed"

export RUSTUP_TOOLCHAIN="${SDK_TOOLCHAIN:-1.96.0}"
export CARGO_TARGET_DIR="${RATTLE_SDK_CARGO_TARGET:-$PWD/target/parity/cargo}"
rattle_begin_reference "$run" "$manifest"
"$compiler" build "$base/pace.rt" -o "$run/pace.wasm" --smt-dir "$run/proof"
for strategy in sort rank; do
    options=()
    if [[ $strategy == rank ]]; then options=(--no-default-features); else options=(--features sort); fi
    stellar contract build --optimize=true --locked --manifest-path "$manifest" \
        --package laps "${options[@]}" --out-dir "$run/$strategy"
    "$compiler" build-sdk --manifest-path "$manifest" --package laps "${options[@]}" \
        --profile release --unverified --expect-spec "$run/pace.wasm" -o "$run/$strategy.wasm"
    cmp "$run/$strategy/laps.wasm" "$run/$strategy.wasm"
    "$compiler" inspect-sdk "$run/pace.wasm" --expect-spec "$run/$strategy.wasm"
    "$compiler" migrate "$manifest" --package laps "${options[@]}" --out "$run/$strategy/source"
    "$compiler" build "$run/$strategy/source/laps.rt" --unverified -o "$run/port-$strategy.wasm"
    "$compiler" inspect-sdk "$run/port-$strategy.wasm" --expect-spec "$run/$strategy.wasm"
done
"$compiler" build-sdk "$manifest" --package laps --all-features --unverified -o "$run/all.wasm"
cmp "$run/all.wasm" "$run/sort.wasm"

export RATTLE_PARITY_OBSERVED="$run/observed"
export RATTLE_PARITY_ARTIFACTS="$run"
CARGO_TARGET_DIR="$PWD/target/host" cargo test --locked --manifest-path compiler/tests/host/Cargo.toml \
    --features sdk-projects --test parity -- sdk_projects:: --nocapture
(cd "$run" && shasum -a 256 pace.wasm rank.wasm sort.wasm port-rank.wasm port-sort.wasm > sha256.txt)
rattle_record_compiler "$compiler" "$run"
for file in pace.wasm rank.wasm sort.wasm port-rank.wasm port-sort.wasm proof invocations.csv subcalls.csv costs.csv sizes.csv arguments.csv sha256.txt compiler.sha256 build.json; do
    if [[ -e "$out/$file" || -L "$out/$file" ]]; then mv "$out/$file" "$run/previous-$file"; fi
    mv "$run/$file" "$out/$file"
done
echo "Verified pace.wasm, Rust SDK builds, unverified ports and host reports are in examples/pace/out."
