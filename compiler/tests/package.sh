#!/usr/bin/env bash
# Exercise the single-file release away from the checkout and developer tools.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp target/dist/rattle-soroban "$work/"
cp examples/verified-counter/{Makefile,counter.rt} "$work/"
cp examples/verification-failures/wrong-increment.rt "$work/"
cd "$work"
mkdir "empty home"
export HOME="$PWD/empty home" PATH="$PWD:/usr/bin:/bin"
unset LD_LIBRARY_PATH Z3_LIBRARY_PATH_OVERRIDE XDG_CACHE_HOME

make build
rattle-soroban verify out/proof/spec.json out/counter.wasm
test -s out/proof/model.rt
cp out/counter.wasm original.wasm
if rattle-soroban build wrong-increment.rt -o out/counter.wasm > failure.log 2>&1; then
    echo 'The bundled prover accepted an incorrect increment.' >&2
    exit 1
fi
grep -q 'Actual result    2' failure.log
cmp original.wasm out/counter.wasm
rattle-soroban build counter.rt --unverified
cmp original.wasm out/unverified/counter.wasm

if [[ $(uname -s) == Linux ]]; then
    # A system Z3 installation must never hide an incomplete bundle.
    cache=$HOME/.cache/rattle-soroban
    test -s "$cache"/*/lib/libz3.so*
    XDG_CACHE_HOME="$PWD/another cache" rattle-soroban --help >/dev/null
    test -x "$PWD/another cache/rattle-soroban"/*/bin/rattle-soroban
fi
