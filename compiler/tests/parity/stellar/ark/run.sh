#!/usr/bin/env bash
# The upstream Rust dependency example runs outside the direct port suite.
# Keep its over-budget result visible and reproduce the separate SDK demo
# with a finite CPU allowance. Neither guest here has Rattle proof rules.
set -euo pipefail
cd "$(dirname "$0")/../../../../.."
export LC_ALL=C
base=compiler/tests/parity
case_dir=$base/stellar/ark
out=$PWD/target/stellar
compiler=${RATTLE:-"$PWD/target/debug/rattle-soroban"}
export RUSTUP_TOOLCHAIN=${SDK_TOOLCHAIN:-1.96.0}
revision=2c482d3eafba836731fcde04569bf07aeac0aeaa
mkdir -p "$out"
work=$(mktemp -d "$out/ark.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
run=$work/results
mkdir -p "$work/input/src" "$run"
while read -r digest file; do
    dest="$work/input/src/${file##*/}"
    if [[ -n ${STELLAR_EXAMPLES:-} ]]; then
        cp "$STELLAR_EXAMPLES/$file" "$dest"
    else
        curl -fsS --retry 3 "https://raw.githubusercontent.com/stellar/soroban-examples/$revision/$file" -o "$dest"
    fi
    hash=$(shasum -a 256 "$dest")
    [[ ${hash%% *} == "$digest" ]] || { echo "Unexpected contents in $file at $revision" >&2; exit 1; }
done < "$case_dir/SHA256SUMS"

# Use the same reviewed manifest for both builds. No external workspace,
# local configuration or project build script comes from the archive.
manifest=$work/input/Cargo.toml
cp "$case_dir/guest.toml" "$manifest"
cp "$base/Cargo.lock" "$work/input/Cargo.lock"
cargo metadata --manifest-path "$manifest" --format-version 1 --filter-platform wasm32v1-none >/dev/null
export CARGO_TARGET_DIR="$out/cargo"
stellar contract build --locked --optimize=true --manifest-path "$manifest" --out-dir "$run"
reference="$run/soroban_ark_bn254_contract.wasm"
"$compiler" build-sdk "$manifest" --unverified --expect-spec "$reference" -o "$run/sdk.wasm"
cmp "$reference" "$run/sdk.wasm"
"$compiler" inspect-sdk "$run/sdk.wasm" --expect-spec "$reference"
(cd "$run" && shasum -a 256 *.wasm > sha256.txt)
cp "$work/input/Cargo.lock" "$run/Cargo.lock"
export CARGO_TARGET_DIR="$PWD/target/host"
RATTLE_ARK_ARTIFACTS="$run" cargo test --locked \
    --manifest-path compiler/tests/host/Cargo.toml --features ark-example --test ark-example -- --nocapture
test -s "$run/budget.csv"
if [[ -e $out/ark || -L $out/ark ]]; then mv "$out/ark" "$work/previous"; fi
mv "$run" "$out/ark"
echo "SDK artifacts and budget results are in target/stellar/ark."
