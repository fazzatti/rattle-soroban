#!/usr/bin/env bash
# Linux produces verified modules and their specifications. Both packaged
# compilers must reproduce the modules and reject tampered inputs without a VM.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
inputs="$root/target/replay"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export LC_ALL=C
for source in compiler/tests/parity/*/contract.rt; do
    folder=${source%/*}
    printf 'case_%s\t%s\n' "${folder##*/}" "$source"
done > "$work/contracts"
printf 'case_desk\tcompiler/tests/parity/files/desk.rt\n' >> "$work/contracts"
while IFS=$'\t' read -r name source; do
    printf 'example_%s\t%s\n' "$name" "$source"
done < compiler/tests/host/public.tsv >> "$work/contracts"
if [[ ${1:-} == --prepare ]]; then
    mkdir "$inputs"
    while IFS=$'\t' read -r name source; do
        proof="$work/$name"
        target/debug/rattle-soroban build "$source" --smt-dir "$proof" -o "$inputs/$name.wasm"
        cp "$proof/spec.json" "$inputs/$name.json"
    done < "$work/contracts"
    exit 0
fi

# Derive the required files independently on each platform.
awk '{print $1 ".json"; print $1 ".wasm"}' "$work/contracts" | sort > "$work/expected"
(cd "$inputs" && printf '%s\n' *) | sort | diff -u "$work/expected" -
cp target/dist/rattle-soroban "$work/"
cd "$work"
unset LD_LIBRARY_PATH DYLD_LIBRARY_PATH Z3_LIBRARY_PATH_OVERRIDE XDG_CACHE_HOME
export HOME="$work/new home" PATH="/usr/bin:/bin"
mkdir "$HOME"
tag=$(bash "$root/release/version.sh")
test "$(./rattle-soroban --version)" = "rattle-soroban ${tag#v}"
while IFS=$'\t' read -r name source; do
    module="$inputs/$name.wasm"
    spec="$inputs/$name.json"
    ./rattle-soroban build "$root/$source" --unverified -o rebuilt.wasm
    cmp "$module" rebuilt.wasm
    ./rattle-soroban verify "$spec" rebuilt.wasm
    ./rattle-soroban client rebuilt.wasm > "$name.client"
    test -s "$name.client"

    # Append a valid custom section. The SDK interface is unchanged but
    # the specification must reject the different module.
    cp rebuilt.wasm other.wasm
    printf '\000\005\004test' >> other.wasm
    ./rattle-soroban inspect-sdk other.wasm --expect-spec "$module" > /dev/null
    if ./rattle-soroban verify "$spec" other.wasm > mismatch 2>&1; then
        echo "The compiler accepted a modified $name module." >&2
        exit 1
    fi
    grep -q 'Wasm differs from the canonical module' mismatch
    grep -q 'Verification stopped' mismatch
done < "$work/contracts"
test -s example_counter.client
test -s example_vault.client
cache="$HOME/Library/Caches/rattle-soroban"
if [[ $(uname -s) == Linux ]]; then cache="$HOME/.cache/rattle-soroban"; fi
test -s "$cache"/*/prover/UPSTREAM_COMMIT
test -s "$cache"/*/notices/compiler-dependencies.txt
test -s "$cache"/*/soroban-stdlib/LICENSE
test -s "$cache"/*/z3-LICENSE
echo "Replayed every Rattle contract fixture and rejected modified Wasm."
