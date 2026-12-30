#!/usr/bin/env bash
# Exercise actual Stellar CLI discovery and dispatch. All projects are local.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
bin="$work/tools with spaces"
mkdir "$bin"
compiler=${RATTLE:-"$root/target/debug/rattle-soroban"}
[[ $compiler == /* ]] || compiler=$root/$compiler
ln -s "$compiler" "$bin/rattle-soroban"
cp "${RATTLE_PLUGIN:-plugin/stellar-rattle}" "$bin/stellar-rattle"
export PATH="$bin:$PATH" XDG_CONFIG_HOME="$work/config" NO_COLOR=1
mkdir -p "$XDG_CONFIG_HOME/stellar"
printf '[settings]\ndotenv_parent_resolution = false\n' > "$XDG_CONFIG_HOME/stellar/config.toml"
cd "$work"

reject() {
    local reason=$1
    shift
    if stellar rattle "$@" > "$work/problem" 2>&1; then
        printf 'Unexpected success: stellar rattle %s\n' "$*" >&2
        exit 1
    fi
    grep -F -- "$reason" "$work/problem" > /dev/null || { cat "$work/problem" >&2; exit 1; }
}

stellar plugin ls > plugins
grep -Eq '^[[:space:]]*rattle[[:space:]]*$' plugins
stellar rattle --help > help
grep -F 'stellar rattle migrate' help >/dev/null
stellar rattle new --help > new-help
grep -F 'stellar rattle new <directory>' new-help >/dev/null
test ! -e ./--help
stellar rattle --version > version
rattle-soroban --version > compiler-version
cmp version compiler-version

# The release must stay paired when only a debug compiler is visible.
# Adding both checkout directories should switch the plugin and compiler
# together, including when launched from outside the checkout.
(
    mkdir -p checkout/plugin checkout/target/debug
    cp "$bin/stellar-rattle" checkout/plugin/
    export DEV_BINARY="$compiler" TRACE_FILE="$work/debug-used"
    cat > checkout/target/debug/rattle-soroban <<'SCRIPT'
#!/usr/bin/env bash
printf '%s\n' "$0" > "$TRACE_FILE"
exec "$DEV_BINARY" "$@"
SCRIPT
    chmod +x checkout/target/debug/rattle-soroban
    PATH="$work/checkout/target/debug:$PATH" stellar rattle --version > paired
    cmp version paired
    test ! -e "$TRACE_FILE"
    cd checkout
    export PATH="$PWD/plugin:$PWD/target/debug:$PATH"
    cd "$work"
    stellar rattle --version > development
    cmp version development
    test "$(cat "$TRACE_FILE")" = "$work/checkout/target/debug/rattle-soroban"
)
stellar rattle --version > restored
cmp version restored

reject 'No contract found' build
reject 'No contract found' verify --compare baseline.json
reject 'No contract found' verify --counterexample case.json
reject 'Linked verification stopped' verify-linked missing.toml
reject 'No violation reproduced' replay-case missing.rt bad.json
reject 'Usage' new
reject 'stellar rattle new' unknown
stellar rattle new "my project"
cp "my project/contract.rt" original
reject 'Existing files' new "my project"
cmp original "my project/contract.rt"
cd "my project"
stellar rattle build --unverified
test -s out/unverified/contract.wasm
stellar rattle inspect-sdk out/unverified/contract.wasm --expect-spec out/unverified/contract.wasm
reject 'requires --unverified' build-sdk Cargo.toml
test ! -e out/contract.wasm
cp contract.rt "second contract.rt"
reject 'Multiple contracts' build
stellar rattle build "second contract.rt" --unverified -o "other output.wasm"
cmp out/unverified/contract.wasm "other output.wasm"
mv "second contract.rt" ../other.rt

# The hosted macOS runner cannot launch nested virtual machines. Still
# exercise verification failure, discovery and compilation on that platform.
if [[ ${1:-} != --without-vm ]]; then
    stellar rattle verify --function hello > focused
    grep -F 'Verification complete for hello.' focused
    grep -F 'ensures {' focused >/dev/null
    if grep -Fq 'All functions verified.' focused; then exit 1; fi
    reject 'No public entry point' verify contract.rt --function missing
    reject 'whole-contract' verify --function hello --smt-dir partial
    test ! -e partial
    stellar rattle verify --verbose --expand --explain > check
    grep -F 'Proof scope' check
    grep -F 'Expanded obligations' check
    grep -F 'All functions verified.' check
    test ! -e out/contract.wasm
    stellar rattle build --smt-dir out/proof
    cmp out/unverified/contract.wasm out/contract.wasm
    stellar rattle verify out/proof/spec.json out/contract.wasm
    stellar rattle verify --compare out/proof/receipt.json > compared
    grep -F 'Previous guarantees retained' compared
    stellar rattle verify --counterexample 'unexpected case.json'
    test ! -e 'unexpected case.json'
    stellar rattle client out/contract.wasm --name GreetingClient > client.txt
    grep -F 'GreetingClient' client.txt >/dev/null
    stellar rattle interface out/contract.wasm --name GreetingAPI > interface.txt
    grep -F 'GreetingAPI' interface.txt >/dev/null
    sed '/String::from_str/s/World/Stellar/' ../original > contract.rt
    reject 'Verification failed' build
    cmp out/unverified/contract.wasm out/contract.wasm
fi
reject 'always checks' verify --unverified

cd "$work"
# Use the real workspace fixture. This also checks that the CLI's external
# test module and workspace dependency survive migration unchanged.
stellar contract init "rust workspace"
cp -R "rust workspace" original-workspace
cd "rust workspace"
stellar rattle migrate --dry-run
stellar rattle migrate --package hello-world --no-default-features --dry-run
diff -r ../original-workspace .
stellar rattle migrate
cmp Cargo.toml ../original-workspace/Cargo.toml
diff -r ../original-workspace/contracts contracts
source_file=rattle/hello-world.rt
grep -F 'ensures { result.len() == 2 }' "$source_file" >/dev/null
grep -F 'ensures { result.get_unchecked(0) == "Hello" }' "$source_file" >/dev/null
grep -F 'ensures { result.get_unchecked(1) == to }' "$source_file" >/dev/null
reject 'already exists' migrate
stellar rattle build --unverified
test -s out/unverified/hello-world.wasm
if [[ ${1:-} != --without-vm ]]; then
    stellar rattle build
    cmp out/unverified/hello-world.wasm out/hello-world.wasm
fi
test ! -e Cargo.lock
test ! -e target
echo 'Stellar CLI discovery, project creation, verification modes and migration passed.'
