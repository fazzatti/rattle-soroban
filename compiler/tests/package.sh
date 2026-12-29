#!/usr/bin/env bash
# Exercise the single-file release away from the checkout and developer tools.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# On APFS the relocated copy can share disk blocks with the launcher.
# Keep the ordinary copy for other platforms and cross-volume work dirs.
if [[ $(uname -s) != Darwin ]] || ! cp -c target/dist/rattle-soroban "$work/"; then
    cp target/dist/rattle-soroban "$work/"
fi
cp examples/contract.mk examples/build.sh "$work/"
mkdir "$work/example"
cp examples/verified-counter/{Makefile,counter.rt} "$work/example/"
cp examples/vault/vault.rt "$work/example/"
cp examples/verification-failures/wrong-increment.rt "$work/example/"
cd "$work/example"
mkdir "empty home"
export HOME="$PWD/empty home" PATH="$work:/usr/bin:/bin"
unset LD_LIBRARY_PATH Z3_LIBRARY_PATH_OVERRIDE XDG_CACHE_HOME

make build
rattle-soroban verify out/proof/spec.json out/counter.wasm
test -s out/proof/model.rt
cp out/counter.wasm original.wasm
rattle-soroban verify counter.rt --function get > focused.log
grep -q 'read_count(COUNT) applied' focused.log
grep -q 'Verification complete for get.' focused.log
test "$(grep -c '✓ L' focused.log)" -eq 2
if grep -q 'All functions verified.' focused.log; then exit 1; fi
cmp original.wasm out/counter.wasm
if rattle-soroban build wrong-increment.rt -o out/counter.wasm > failure.log 2>&1; then
    echo 'The bundled prover accepted an incorrect increment.' >&2
    exit 1
fi
grep -q 'Actual result    2' failure.log
cmp original.wasm out/counter.wasm
rattle-soroban build counter.rt --unverified
cmp original.wasm out/unverified/counter.wasm

# The typed path must also produce its theorem, replay, read its own ABI
# and emit identical bytes with the prover disabled.
rattle-soroban build vault.rt --smt-dir out/vault-proof
rattle-soroban verify out/vault-proof/spec.json out/vault.wasm
test -s out/vault-proof/model.rt
rattle-soroban client out/vault.wasm --name Vault > vault-client.rt
grep -q 'fn preview_deposit(assets: i128)' vault-client.rt
rattle-soroban interface out/vault.wasm --name Shares > vault-interface.rt
grep -q 'trait Shares' vault-interface.rt
grep -q 'fn __constructor(' vault-interface.rt
grep -q 'struct Deposit' vault-interface.rt
rattle-soroban build vault.rt --unverified
cmp out/vault.wasm out/unverified/vault.wasm

if [[ $(uname -s) == Linux ]]; then
    # A system Z3 installation must never hide an incomplete bundle.
    cache=$HOME/.cache/rattle-soroban
    test -s "$cache"/*/lib/libz3.so*
    XDG_CACHE_HOME="$PWD/another cache" rattle-soroban --help >/dev/null
    test -x "$PWD/another cache/rattle-soroban"/*/bin/rattle-soroban
fi
