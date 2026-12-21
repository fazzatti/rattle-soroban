#!/usr/bin/env bash
# Input is a directory containing just the two tested release binaries.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
tag=$(bash "$root/release/version.sh")
cd "${1:?Supply the directory with the two platform binaries.}"
mac=rattle-soroban-macos-arm64
linux=rattle-soroban-linux-x86_64
test -s "$mac" && test -s "$linux" || { echo 'Both release binaries are required.' >&2; exit 1; }
for file in install.sh stellar-rattle LICENSE SHA256SUMS; do
    if [[ -e $file || -L $file ]]; then echo "$file already exists." >&2; exit 1; fi
done
cp "$root/plugin/stellar-rattle" "$root/LICENSE" .
hash() {
    local digest
    digest=$(shasum -a 256 "$1")
    digest=${digest%% *}
    [[ $digest =~ ^[a-f0-9]{64}$ ]] || { echo "Could not hash $1." >&2; exit 1; }
    printf '%s' "$digest"
}
mac_sha=$(hash "$mac")
linux_sha=$(hash "$linux")
plugin_sha=$(hash stellar-rattle)
sed -e "s/@TAG@/$tag/g" \
    -e "s/@MACOS_SHA@/$mac_sha/g" \
    -e "s/@LINUX_SHA@/$linux_sha/g" \
    -e "s/@PLUGIN_SHA@/$plugin_sha/g" \
    "$root/release/install.sh" > install.sh
chmod 755 install.sh stellar-rattle "$mac" "$linux"
shasum -a 256 "$mac" "$linux" stellar-rattle install.sh LICENSE > SHA256SUMS
shasum -a 256 -c SHA256SUMS
