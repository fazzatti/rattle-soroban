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
source compiler/tests/parity/resources/compiler.sh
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
    package=${file%/src/*}
    member=${package//\//_}
    if [[ "$file" == */tests/data/* ]]; then
        package=${file%/tests/data/*}
        member=${package//\//_}
        dest="$run/fixtures/$member/${file#*/tests/data/}"
    else
        dest="$work/input/$member/src/${file#*/src/}"
    fi
    mkdir -p "${dest%/*}"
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
    if [[ "$file" == */src/lib.rs && "$member" != workspace_contract_a_interface ]]; then
        echo "$member" >> "$run/contracts"
    fi
done < "$inputs/SHA256SUMS"

# Supply our reviewed dependencies and release profile. The copied lock
# supplies the exact third-party versions. Cargo updates local members only.
# The workspace pair shares a client/trait library. It supplies declarations
# to both packages, without adding any separate artifact to the export count.
cat > "$work/input/workspace_contract_a_interface/Cargo.toml" <<'END'
[package]
name = "soroban-workspace-contract-a-interface"
version = "0.1.0"
edition = "2021"
publish = false
[lib]
crate-type = ["rlib"]
[dependencies]
soroban-sdk = { workspace = true }
END
manifest="$work/input/Cargo.toml"
{
    printf '[workspace]\nmembers = [\n'
    echo '    "workspace_contract_a_interface",'
    while read -r member; do
        printf '    "%s",\n' "$member"
        features=
        if [[ "$member" == alloc || "$member" == eth_abi ]]; then features=', features = ["alloc"]'; fi
        cat > "$work/input/$member/Cargo.toml" <<END
[package]
name = "reference-$member"
version = "0.1.0"
edition = "2021"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
soroban-sdk = { workspace = true$features }
END
        if [[ "$member" == workspace_contract_[ab] ]]; then
            echo 'soroban-workspace-contract-a-interface = { path = "../workspace_contract_a_interface" }' >> "$work/input/$member/Cargo.toml"
        fi
        if [[ "$member" == token ]]; then
            echo 'soroban-token-sdk = "=30.1.0"' >> "$work/input/$member/Cargo.toml"
        fi
        if [[ "$member" == eth_abi ]]; then
            echo 'alloy-sol-types = { version = "=1.3.1", default-features = false }' >> "$work/input/$member/Cargo.toml"
        fi
        if [[ "$member" == liquidity_pool ]]; then
            echo 'num-integer = { version = "=0.1.47", default-features = false, features = ["i128"] }' >> "$work/input/$member/Cargo.toml"
        fi
    done < "$run/contracts"
    printf ']\n'
    sed -n '/^resolver =/,$p' "$base/Cargo.toml"
} > "$manifest"
cp "$base/Cargo.lock" "$work/input/Cargo.lock"
cargo metadata --manifest-path "$manifest" --format-version 1 --filter-platform wasm32v1-none > /dev/null
rattle_begin_reference "$run" "$manifest"
# Two callers use contractimport! with paths relative to their own
# manifest. Build the real prerequisites in this isolated workspace before
# either compiler sees the callers, then check their bytes stayed identical.
import_source() {
    local member=$1 file=$2
    local folder="$work/input/${3:-$member}/target/wasm32v1-none/release"
    mkdir -p "$folder"
    CARGO_TARGET_DIR="$out/cargo" stellar contract build --locked --optimize=true \
        --manifest-path "$manifest" --package "reference-$member" --out-dir "$folder"
    mv "$folder/reference_$member.wasm" "$folder/$file.wasm"
    printf '%s\t%s\n' "$folder/$file.wasm" "$run/rust/reference_$member.wasm" >> "$work/imports"
}
import_source cross_contract_contract_a soroban_cross_contract_a_contract contract_a
import_source atomic_swap soroban_atomic_swap_contract
"$compiler" migrate "$work/input" --out "$run/source"
CARGO_TARGET_DIR="$out/cargo" stellar contract build --locked --optimize=true --manifest-path "$manifest" --out-dir "$run/rust"
while IFS=$'\t' read -r input compiled; do
    cmp "$input" "$compiled"
done < "$work/imports"
while read -r member; do
    name=${member//-/_}
    reference="$run/rust/reference_$name.wasm"
    CARGO_TARGET_DIR="$out/cargo" "$compiler" build-sdk "$manifest" --unverified \
        --package "reference-$member" --expect-spec "$reference" -o "$work/sdk.wasm"
    cmp "$reference" "$work/sdk.wasm"
    "$compiler" build "$run/source/reference-$member.rt" --unverified -o "$run/rattle/$name.wasm"
    "$compiler" inspect-sdk "$run/rattle/$name.wasm" --expect-spec "$reference"
done < "$run/contracts"

# Use generated rules as written, except on explicitly reviewed ports.
# Both proof passes must check the same bytes as the unannotated port.
# A missing method, pending rule or changed module fails this gate.
python3 -B "$inputs/test_annotate.py"
mkdir -p "$run/reviewed"
while read -r member _; do
    name=${member//-/_}
    src="$run/source/reference-$member.rt"
    proof="$run/proofs/$name"
    if [[ -f "$inputs/rules/$name.rules" ]]; then
        python3 -B "$inputs/annotate.py" "$src" "$inputs/rules/$name.rules" > "$run/reviewed/$name.rt"
        src="$run/reviewed/$name.rt"
    fi
    if grep -Fq '// TODO: specify ' "$src"; then
        echo "Missing migration rules for $name." >&2
        exit 1
    fi
    "$compiler" build "$src" --smt-dir "$proof" -o "$work/verified-$name.wasm"
    cmp "$work/verified-$name.wasm" "$run/rattle/$name.wasm"
done < "$inputs/verified.txt"
python3 -B "$inputs/check_proofs.py" "$run" > "$run/verified.tsv"

rattle_build_delegate "$out/cargo" "$run"
export CARGO_TARGET_DIR="$PWD/target/host"
export RATTLE_PARITY_ARTIFACTS="$run"
export RATTLE_PARITY_OBSERVED="$run/observed"
suite=(cargo test --manifest-path "$host/Cargo.toml" --locked --features stellar-examples --test parity)
unset RATTLE_PARITY_REPORT
"${suite[@]}" -- stellar:: --skip stellar::every_export_matches
RATTLE_PARITY_REPORT="$run/observed" "${suite[@]}" -- --exact stellar::every_export_matches --nocapture
(cd "$run/support" && shasum -a 256 -c sha256.txt)
(cd "$run" && shasum -a 256 rust/*.wasm rattle/*.wasm > sha256.txt)
rattle_record_compiler "$compiler" "$run"
if [[ -d "$out/latest" ]]; then mv "$out/latest" "$work/previous"; fi
mv "$run" "$out/latest"
echo "Compared the migrated guests in target/stellar/latest. See verified.tsv for proved entry points."
