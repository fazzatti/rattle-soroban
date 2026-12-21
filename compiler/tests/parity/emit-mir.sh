#!/usr/bin/env bash
# Cargo's workspace-only wrapper adds one diagnostic output to the same
# rustc invocation that Stellar CLI uses to generate the reference Wasm.
set -euo pipefail
name=
guest=false
prev=
for arg in "$@"; do
    if [[ $prev == --crate-name && $arg == reference_* ]]; then
        name=${arg#reference_}
    fi
    if [[ $prev == --target && $arg == wasm32v1-none ]]; then
        guest=true
    fi
    prev=$arg
done
if [[ $guest == true && -n $name ]]; then
    exec "$@" --emit="mir=${RATTLE_PARITY_MIR:?}/$name.mir"
fi
exec "$@"
