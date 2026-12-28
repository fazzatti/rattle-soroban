#!/usr/bin/env bash
# Rebuild a guest with two local libraries and an external Wasm import.
# Use checked source files only. The upstream workspace also contains
# unrelated tools, build scripts and test dependencies.
set -euo pipefail
cd "$(dirname "$0")/../../../../.."
export LC_ALL=C RUSTUP_TOOLCHAIN=${SDK_TOOLCHAIN:-1.96.0}
revision=2c482d3eafba836731fcde04569bf07aeac0aeaa
base=compiler/tests/parity/stellar/workspace
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
out=$PWD/target/stellar
mkdir -p "$out"
work=$(mktemp -d "$out/workspace.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
run=$work/results
mkdir -p "$run"
while read -r digest file; do
    dest=$work/input/$file
    # Read the upstream test as fixture data only, outside the Cargo tree.
    if [[ $file == privacy-pools/contract/src/test.rs ]]; then
        dest=$work/inputs.rs
    fi
    mkdir -p "${dest%/*}"
    if [[ -n ${STELLAR_EXAMPLES:-} ]]; then
        cp "$STELLAR_EXAMPLES/$file" "$dest"
    else
        curl -fsS --retry 3 "https://raw.githubusercontent.com/stellar/soroban-examples/$revision/$file" -o "$dest"
    fi
    hash=$(shasum -a 256 "$dest")
    [[ ${hash%% *} == "$digest" ]] || { echo "Unexpected contents in $file at $revision" >&2; exit 1; }
done < "$base/SHA256SUMS"
python3 -B "$base/fixtures.py" "$work/inputs.rs" "$run/fixtures"
manifest=$work/input/Cargo.toml
cp "$base/workspace.toml" "$manifest"
cp "$base/verifier.toml" "$work/input/groth16_verifier/contracts/bls12_381_verifier/Cargo.toml"
cp "$base/contract.toml" "$work/input/privacy-pools/contract/Cargo.toml"
for name in lean-imt zk; do
    cp "$base/$name.toml" "$work/input/privacy-pools/libs/$name/Cargo.toml"
done
# Reuse the host's pinned versions for the SDK and helper library.
cp compiler/tests/host/Cargo.lock "$work/input/Cargo.lock"
export CARGO_TARGET_DIR="$out/cargo"
cargo metadata --manifest-path "$manifest" --format-version 1 --filter-platform wasm32v1-none > /dev/null
import="$work/input/groth16_verifier/target/wasm32v1-none/release"
mkdir -p "$import"
# Each compiler sees its own prerequisite under the import's relative path.
for mode in reference sdk; do
    for item in bls12_381_verifier privacy-pools; do
        name=${item//-/_}
        reference=$run/$name.wasm
        if [[ $mode == reference ]]; then
            stellar contract build --locked --optimize=true --manifest-path "$manifest" \
                --package "$item" --out-dir "$run"
            wasm=$reference
        else
            wasm=$run/sdk_$name.wasm
            "$compiler" build-sdk "$manifest" --package "$item" --unverified \
                --expect-spec "$reference" -o "$wasm"
            cmp "$reference" "$wasm"
            "$compiler" inspect-sdk "$wasm" --expect-spec "$reference"
        fi
        if [[ $item == bls12_381_verifier ]]; then
            cp "$wasm" "$import/$name.wasm"
        fi
    done
done
cp "$work/input/Cargo.lock" "$run/Cargo.lock"
(cd "$run" && shasum -a 256 *.wasm fixtures/*.bin > sha256.txt)
CARGO_TARGET_DIR="$PWD/target/host" RATTLE_WORKSPACE_ARTIFACTS="$run" \
    cargo test --locked --manifest-path compiler/tests/host/Cargo.toml \
    --features sdk-projects --test sdk-workspace -- --nocapture
if [[ -e $out/workspace || -L $out/workspace ]]; then mv "$out/workspace" "$work/previous"; fi
mv "$run" "$out/workspace"
echo "Compared both workspace packages under target/stellar/workspace."
