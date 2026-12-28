#!/usr/bin/env bash
# Hosted macOS runners cannot launch the bundled VM. Rebuild each contract
# and run the Wasm check against the spec produced by the Linux proof job.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
inputs=$(cd "${1:-target/parity}" && pwd)
samples=$(cd "${2:-target/stellar/latest}" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Check the guest list against the checkout before touching the package.
# Checking the list against the uploaded files alone could miss a guest
# that was omitted from both.
export LC_ALL=C
{
    for file in compiler/tests/parity/*/contract.rt; do
        dir=${file%/*}
        echo "${dir##*/}"
    done
    for file in compiler/tests/host/guest/*/Cargo.toml; do
        dir=${file%/*}
        echo "example_${dir##*/}"
    done
} | sort > "$work/expected"
cut -f1 "$inputs/pairs.tsv" | sort > "$work/received"
diff -u "$work/expected" "$work/received" || {
    echo 'The list of paired contracts differs from the checkout.' >&2
    exit 1
}
awk '$2 != "workspace/contract_a_interface/src/lib.rs" && $2 ~ /\/src\/lib\.rs$/ { sub(/\/src\/lib\.rs$/, "", $2); gsub("/", "_", $2); print $2 }' \
    compiler/tests/parity/stellar/SHA256SUMS | sort > "$work/samples"
sort "$samples/contracts" > "$work/received"
diff -u "$work/samples" "$work/received" || {
    echo 'The list of migrated Stellar examples differs from the pinned upstream inputs.' >&2
    exit 1
}
for bundle in "$inputs" "$inputs/migrated" "$samples"; do
    (cd "$bundle" && shasum -a 256 rust/*.wasm rattle/*.wasm | diff -u sha256.txt -)
    for report in arguments shapes invocations sizes; do
        test -s "$bundle/$report.csv"
    done
done
# Recreate the expected entry and digest list from the checkout, including
# every rule added to a migration. This also checks the saved source inside
# each spec and any separate per-item or induction queries.
python3 -B compiler/tests/parity/stellar/check_proofs.py "$samples" > "$work/verified.tsv"
diff -u "$samples/verified.tsv" "$work/verified.tsv"
cp target/dist/rattle-soroban "$work/"
cd "$work"
unset LD_LIBRARY_PATH DYLD_LIBRARY_PATH Z3_LIBRARY_PATH_OVERRIDE XDG_CACHE_HOME
export HOME="$work/new home" PATH="/usr/bin:/bin"
mkdir "$HOME"
tag=$(bash "$root/release/version.sh")
[[ $(./rattle-soroban --version) == "rattle-soroban ${tag#v}" ]]
# Exercise every guest on each platform without invoking the upstream VM.
# The Linux proof job supplied the specifications and both sets of bytes.
mkdir checked
reject_modified() {
    # Append a valid empty custom section named "test". A parser must
    # still accept it. Only the original module matches this specification.
    cp "$module" other.wasm
    printf '\000\005\004test' >> other.wasm
    ./rattle-soroban inspect-sdk other.wasm --expect-spec "$module" > /dev/null
    if [[ $1 == paired ]]; then ./rattle-soroban client other.wasm > /dev/null; fi
    if ./rattle-soroban verify "$spec" other.wasm > mismatch 2>&1; then
        echo "The compiler accepted a modified $name module." >&2
        exit 1
    fi
    grep -q 'Wasm differs from the canonical module' mismatch
    grep -q 'Verification stopped' mismatch
}
count=0
while IFS=$'\t' read -r name source migration; do
    [[ $source == compiler/tests/parity/*/contract.rt || $source == examples/*/*.rt ]]
    [[ $migration == reference-*.rt || $migration == apps/example-*.rt ]]
    [[ $source != *..* && $migration != *..* ]]
    mkdir "checked/$name"
    module="checked/$name/original.wasm"
    spec="$inputs/proofs/$name/spec.json"
    ./rattle-soroban build "$root/$source" --unverified -o "$module"
    cmp "$inputs/rattle/$name.wasm" "$module"
    ./rattle-soroban verify "$spec" "$module"
    ./rattle-soroban build "$inputs/migrated/source/$migration" --unverified -o migrated.wasm
    cmp "$inputs/migrated/rattle/$name.wasm" migrated.wasm
    if [[ $name == example_counter || $name == example_vault ]]; then
        ./rattle-soroban client "$module" > "$name.client"
        test -s "$name.client"
    fi
    reject_modified paired
    count=$((count+1))
done < "$inputs/pairs.tsv"
sample_count=0
verified_count=0
while read -r member; do
    name=${member//-/_}
    ./rattle-soroban build "$samples/source/reference-$member.rt" --unverified -o sample.wasm
    cmp "$samples/rattle/$name.wasm" sample.wasm
    if [[ -d "$samples/proofs/$name" ]]; then
        module=sample.wasm
        spec="$samples/proofs/$name/spec.json"
        ./rattle-soroban verify "$spec" "$module"
        reject_modified stellar
        verified_count=$((verified_count+1))
    fi
    sample_count=$((sample_count+1))
done < "$samples/contracts"
test "$verified_count" -eq "$(wc -l < "$root/compiler/tests/parity/stellar/verified.txt")"
test -s example_counter.client
test -s example_vault.client
check_count() {
    local files=("$1"/*.wasm)
    [[ ${#files[@]} -eq $2 ]]
}
for kind in rust rattle; do
    check_count "$inputs/$kind" "$count"
    check_count "$inputs/migrated/$kind" "$count"
    check_count "$samples/$kind" "$sample_count"
done
cache="$HOME/Library/Caches/rattle-soroban"
if [[ $(uname -s) == Linux ]]; then cache="$HOME/.cache/rattle-soroban"; fi
test -s "$cache"/*/prover/UPSTREAM_COMMIT
test -s "$cache"/*/notices/compiler-dependencies.txt
test -s "$cache"/*/soroban-stdlib/LICENSE
test -s "$cache"/*/z3-LICENSE
echo "Matched $count annotated builds, $count ports and $sample_count Stellar examples. Replayed and rejected modified Wasm for every annotated module and $verified_count verified Stellar ports."
