#!/usr/bin/env bash
# Use local files as the transport. No network access or installation into
# the user's bin directory is permitted in this test.
set -euo pipefail
cd "$(dirname "$0")/../.."
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
export HOME="$temp/user home" ASSETS="$temp/files" PATH="$temp/tools:$PATH"
mkdir "$HOME" "$ASSETS" "$temp/tools"
export TAG
TAG=$(bash release/version.sh)
[[ $TAG == v*.*.* ]]
cp release/tests/transport/curl "$temp/tools/"
test "$(command -v curl)" = "$temp/tools/curl"
cat > "$temp/tools/uname" <<'UNAME'
#!/bin/sh
printf '%s\n' "$HOST_TEST"
UNAME
chmod +x "$temp/tools/"*
for os in macos-arm64 linux-x86_64; do
    printf '#!/bin/sh\necho "rattle-soroban %s"\n# %s\n' "${TAG#v}" "$os" > "$ASSETS/rattle-soroban-$os"
done
bash release/assemble.sh "$ASSETS" > "$temp/assembled"
(cd "$ASSETS" && shasum -a 256 -c SHA256SUMS) > "$temp/checked"
export HOST_TEST="Darwin arm64"
bash "$ASSETS/install.sh" > "$temp/output"
grep -Fqx 'Try stellar rattle --version.' "$temp/output"
bin=$HOME/.local/bin
cmp "$bin/rattle-soroban" "$ASSETS/rattle-soroban-macos-arm64"
cmp "$bin/stellar-rattle" plugin/stellar-rattle
test -x "$bin/stellar-rattle" && test -x "$bin/rattle-soroban"
"$bin/stellar-rattle" --version | grep -Fxq "rattle-soroban ${TAG#v}"
reject() {
    local message=$1
    shift
    if bash "$ASSETS/install.sh" "$@" > "$temp/log" 2>&1; then
        echo "Installer unexpectedly accepted $*" >&2
        exit 1
    fi
    grep -Fi "$message" "$temp/log" >/dev/null || { cat "$temp/log"; exit 1; }
}
reject 'already exists'
mkdir "$temp/protected"
echo existing > "$temp/protected/stellar-rattle"
reject 'already exists' --bin-dir "$temp/protected"
grep -Fxq existing "$temp/protected/stellar-rattle"
test ! -e "$temp/protected/rattle-soroban"
mkdir "$temp/links"
ln -s missing "$temp/links/rattle-soroban"
reject 'already exists' --bin-dir "$temp/links"
test -L "$temp/links/rattle-soroban"
test ! -e "$temp/links/stellar-rattle"
export HOST_TEST="Linux x86_64"
bash "$ASSETS/install.sh" --bin-dir "$temp/linux tools" > "$temp/output"
cmp "$temp/linux tools/rattle-soroban" "$ASSETS/rattle-soroban-linux-x86_64"
export HOST_TEST="Linux aarch64"
reject 'unsupported' --bin-dir "$temp/unknown"
test ! -e "$temp/unknown"
export HOST_TEST="Darwin arm64"
reject 'usage' --force
reject 'usage' --bin-dir
reject 'usage' --bin-dir --standalone
reject 'usage' --standalone --standalone
reject 'usage' --bin-dir "$temp/one" --bin-dir "$temp/two"
reject 'usage' --standalone --force
HOME="$temp/help-only" bash "$ASSETS/install.sh" --help > "$temp/help"
grep -Fq 'Stellar CLI plugin and its matching compiler' "$temp/help"
grep -Fq 'Install only rattle-soroban' "$temp/help"
test ! -e "$temp/help-only"
# Standalone never fetches the plugin, even if the asset is missing.
mv "$ASSETS/stellar-rattle" "$temp/plugin"
bash "$ASSETS/install.sh" --standalone --bin-dir "$temp/compiler only" > "$temp/output"
cmp "$temp/compiler only/rattle-soroban" "$ASSETS/rattle-soroban-macos-arm64"
test -x "$temp/compiler only/rattle-soroban"
test ! -e "$temp/compiler only/stellar-rattle"
grep -Fxq 'Try rattle-soroban --version.' "$temp/output"
reject 'already exists' --standalone --bin-dir "$temp/compiler only"
# It also ignores an unrelated plugin in the destination.
export HOST_TEST="Linux x86_64"
bash "$ASSETS/install.sh" --bin-dir "$temp/protected" --standalone > "$temp/output"
grep -Fxq existing "$temp/protected/stellar-rattle"
cmp "$temp/protected/rattle-soroban" "$ASSETS/rattle-soroban-linux-x86_64"
mv "$temp/plugin" "$ASSETS/stellar-rattle"
export HOST_TEST="Darwin arm64"
printf 'extra' >> "$ASSETS/stellar-rattle"
reject 'checksum' --bin-dir "$temp/bad-plugin"
test ! -e "$temp/bad-plugin/rattle-soroban"
test ! -e "$temp/bad-plugin/stellar-rattle"
cp plugin/stellar-rattle "$ASSETS/stellar-rattle"
printf 'extra' >> "$ASSETS/rattle-soroban-macos-arm64"
reject 'checksum' --bin-dir "$temp/bad-compiler" --standalone
test ! -e "$temp/bad-compiler/rattle-soroban"
reject 'checksum' --bin-dir "$temp/bad-compiler"
test ! -e "$temp/bad-compiler/rattle-soroban"
test ! -e "$temp/bad-compiler/stellar-rattle"
echo 'Release layout, platform selection, conflicts and checksum failures passed.'
