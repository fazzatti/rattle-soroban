#!/usr/bin/env bash
# Compare local references. The direct suite can build just the three
# applications from the pinned checkout used by CI.
set -euo pipefail
cd "$(dirname "$0")/../.."

mode=${1:-ports}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [[ $mode == ports && -n ${OZ_SOURCE:-} ]]; then
    [[ -z ${OZ_WASM:-} ]] || { echo 'Choose OZ_SOURCE or OZ_WASM.' >&2; exit 1; }
    OZ_WASM=$work/references
    mkdir "$OZ_WASM"
    (
        if [[ -n ${HOST_TOOLCHAIN:-} ]]; then
            export RUSTUP_TOOLCHAIN="$HOST_TOOLCHAIN"
        fi
        export CARGO_TARGET_DIR="$work/cargo"
        for name in rwa-token-example fungible-vault-example nft-enumerable-example; do
            stellar contract build --locked --optimize=true --manifest-path "$OZ_SOURCE/Cargo.toml" \
                --package "$name" --out-dir "$OZ_WASM"
        done
    )
fi
if [[ -z ${OZ_WASM:-} || ! -d "$OZ_WASM" ]]; then
    echo 'Set OZ_WASM to the OpenZeppelin build directory. See compiler/tests/README.md.' >&2
    exit 1
fi
export RATTLE_CLIENT_FIXTURES="$work/examples" RATTLE_ADAPTER_DIR="$work/adapters"
export RATTLE_BINDING_DIR="$work/bindings"
mkdir "$RATTLE_CLIENT_FIXTURES" "$RATTLE_ADAPTER_DIR" "$RATTLE_BINDING_DIR"

for contract in "$OZ_WASM"/*.wasm; do
    # In the pinned workspace, stellar_* are library crates.
    [[ ${contract##*/} == stellar_* ]] && continue
    cp "$contract" "$RATTLE_CLIENT_FIXTURES/"
done
export RATTLE_VAULT_REFERENCE="$RATTLE_CLIENT_FIXTURES/fungible_vault_example.wasm"
export RATTLE_RWA_REFERENCE="$RATTLE_CLIENT_FIXTURES/rwa_token_example.wasm"
export RATTLE_NFT_REFERENCE="$RATTLE_CLIENT_FIXTURES/nft_enumerable_example.wasm"
host() {
    CARGO_TARGET_DIR="$PWD/target/host" cargo test --locked --features openzeppelin \
        --manifest-path compiler/tests/host/Cargo.toml --test examples -- "$@" --test-threads=1
}

# Compare complete applications. Neither contract calls the other. Both
# policies in the RWA tests are real, independently compiled Wasm guests.
if [[ $mode == ports ]]; then
    cargo test --locked --test interfaces -- --exact \
        the_vault_exports_the_full_reference_interface \
        the_rwa_token_exports_the_full_reference_interface \
        the_collection_includes_the_enumerable_and_burnable_reference_interface
    export RATTLE_VERIFIED_PORTS="$work/verified"
    mkdir "$RATTLE_VERIFIED_PORTS"
    for src in examples/{rwa/policy,rwa/rwa,vault/vault,collectible/collectible}.rt; do
        name=${src##*/}
        "${RATTLE:-$PWD/target/debug/rattle-soroban}" build "$src" -o "$RATTLE_VERIFIED_PORTS/${name%.rt}.wasm"
    done
    if [[ -n ${HOST_TOOLCHAIN:-} ]]; then
        export RUSTUP_TOOLCHAIN="$HOST_TOOLCHAIN"
    fi
    CARGO_TARGET_DIR="${RATTLE_OZ_CARGO_TARGET:-$PWD/target/parity/cargo}" \
        stellar contract build --locked --optimize=true \
        --package example-policy --manifest-path compiler/tests/host/Cargo.toml --out-dir "$work"
    export RATTLE_RUST_POLICY="$work/example_policy.wasm"
    host openzeppelin::ports::
    exit
fi
[[ $mode == clients ]] || { echo "Expected ports or clients" >&2; exit 1; }

# Client interoperability exercises forwarded calls separately.
export RATTLE_OPENZEPPELIN=1 RATTLE_CLIENT_THEOREMS=1
export RATTLE_OZ_EXPECTED="$work/methods"
cargo test --locked --test interfaces -- --nocapture --test-threads=1
if [[ -n ${HOST_TOOLCHAIN:-} ]]; then
    export RUSTUP_TOOLCHAIN="$HOST_TOOLCHAIN"
fi
export RATTLE_OZ_COVERAGE="$work/seen" RATTLE_OZ_DISPATCH="$work/dispatch" LC_ALL=C
mkdir "$RATTLE_OZ_COVERAGE" "$RATTLE_OZ_DISPATCH"
host openzeppelin:: --skip openzeppelin::ports::

# Count a module only when a successful nested call returned through the
# reference contract and the generated Rattle adapter in the same invocation.
for path in "$RATTLE_CLIENT_FIXTURES"/*.wasm; do
    name=${path##*/}
    printf '%s\n' "${name%.wasm}"
done | sort > "$work/expected"
for path in "$RATTLE_OZ_COVERAGE"/*; do
    printf '%s\n' "${path##*/}"
done | sort > "$work/observed"
if ! diff -u "$work/expected" "$work/observed"; then
    echo 'Some OpenZeppelin modules have no successful Rattle call.' >&2
    exit 1
fi
count=$(awk 'END {print NR}' "$work/expected")
test "$count" -gt 0
printf '\nOpenZeppelin modules called through verified adapters: %s/%s\n' "$count" "$count"

# Reconcile method names, not just counts. Rejections are compared with
# direct calls on the same ledger state and reported separately.
sort "$RATTLE_OZ_EXPECTED" > "$work/expected-methods"
cut -f1,2 "$RATTLE_OZ_DISPATCH"/* | sort > "$work/observed-methods"
diff -u "$work/expected-methods" "$work/observed-methods"
awk '
    $3 == "return" { passed++ }
    $3 == "reject" { rejected++ }
    { events += $4; writes += $5 }
    END {
        if (!passed || !rejected || passed+rejected != NR || !events || !writes) exit 1
        printf "Direct and forwarded calls matched: %d/%d (%d returns, %d matching rejections)\n", NR, NR, passed, rejected
        printf "Compared %d emitted events and %d calls that changed ledger state\n", events, writes
    }
' "$RATTLE_OZ_DISPATCH"/*
