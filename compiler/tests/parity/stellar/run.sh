#!/usr/bin/env bash
# Compile original Stellar sources and their mechanical ports with the same
# SDK version, overflow checks, optimization profile and host as test-parity.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
export LC_ALL=C
base=compiler/tests/parity
inputs=$base/stellar
host=compiler/tests/host
revision=2c482d3eafba836731fcde04569bf07aeac0aeaa
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
if [[ -n ${SDK_TOOLCHAIN:-} ]]; then
    export RUSTUP_TOOLCHAIN="$SDK_TOOLCHAIN"
fi

out="$PWD/target/stellar"
mkdir -p "$out"
work=$(mktemp -d "$out/run.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
run="$work/results"
mkdir -p "$run"/{rust,rattle,observed}
: > "$run/contracts"
# Never import an external build script or workspace. Check the exact bytes
# of both lib.rs and any external #[cfg(test)] module before parsing them.
while read -r digest file; do
    member=${file%%/*}
    mkdir -p "$work/input/$member/src"
    dest="$work/input/$file"
    if [[ -n ${STELLAR_EXAMPLES:-} ]]; then
        cp "$STELLAR_EXAMPLES/$file" "$dest"
    else
        curl -fsS --retry 3 "https://raw.githubusercontent.com/stellar/soroban-examples/$revision/$file" -o "$dest"
    fi
    hash=$(shasum -a 256 "$dest")
    if [[ ${hash%% *} != "$digest" ]]; then
        echo "Unexpected contents in $file. Use stellar/soroban-examples at $revision." >&2
        exit 1
    fi
    if [[ "$file" == */src/lib.rs ]]; then
        echo "$member" >> "$run/contracts"
    fi
done < "$inputs/SHA256SUMS"

# Supply only our own SDK dependency and release profile. The copied lock
# supplies the exact third-party versions. Cargo updates local members only.
manifest="$work/input/Cargo.toml"
{
    printf '[workspace]\nmembers = [\n'
    while read -r member; do
        printf '    "%s",\n' "$member"
        cat > "$work/input/$member/Cargo.toml" <<END
[package]
name = "reference-$member"
version = "0.1.0"
edition = "2021"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
soroban-sdk = { workspace = true }
END
    done < "$run/contracts"
    printf ']\n'
    sed -n '/^resolver =/,$p' "$base/Cargo.toml"
} > "$manifest"
cp "$base/Cargo.lock" "$work/input/Cargo.lock"
cargo metadata --manifest-path "$manifest" --format-version 1 --filter-platform wasm32v1-none > /dev/null
"$compiler" migrate "$work/input" --out "$run/source"
CARGO_TARGET_DIR="$out/cargo" stellar contract build --locked --manifest-path "$manifest" --out-dir "$run/rust"
while read -r member; do
    name=${member//-/_}
    test -s "$run/rust/reference_$name.wasm"
    "$compiler" build "$run/source/reference-$member.rt" --unverified -o "$run/rattle/$name.wasm"
done < "$run/contracts"

export CARGO_TARGET_DIR="$PWD/target/host"
export RATTLE_PARITY_ARTIFACTS="$run"
export RATTLE_PARITY_OBSERVED="$run/observed"
suite=(cargo test --manifest-path "$host/Cargo.toml" --locked --features stellar-examples --test parity)
unset RATTLE_PARITY_REPORT
"${suite[@]}" -- stellar:: --skip stellar::every_export_matches
RATTLE_PARITY_REPORT="$run/observed" "${suite[@]}" -- --exact stellar::every_export_matches --nocapture
(cd "$run" && shasum -a 256 rust/*.wasm rattle/*.wasm > sha256.txt)
if [[ -d "$out/latest" ]]; then mv "$out/latest" "$work/previous"; fi
mv "$run" "$out/latest"
echo "Compared the migrated guests in target/stellar/latest. Human proof rules are still required."
