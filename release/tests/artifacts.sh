#!/usr/bin/env bash
# Test the assembled assets through the actual installer. The only simulated
# component is the transport to GitHub. No access to the user's home or CLI.
set -euo pipefail
ASSETS=$(cd "${1:?Supply the assembled release directory.}" && pwd)
export ASSETS TAG
cd "$(dirname "$0")/../.."
root=$PWD
TAG=$(bash release/version.sh)
(cd "$ASSETS" && shasum -a 256 -c SHA256SUMS)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/new home" PATH="$root/release/tests/transport:/usr/bin:/bin"
unset LD_LIBRARY_PATH DYLD_LIBRARY_PATH Z3_LIBRARY_PATH_OVERRIDE XDG_CACHE_HOME
mkdir -p "$HOME"
test "$(command -v curl)" = "$root/release/tests/transport/curl"
cd "$work"
bash < "$ASSETS/install.sh"
export PATH="$HOME/.local/bin:/usr/bin:/bin"
test "$(command -v stellar-rattle)" = "$HOME/.local/bin/stellar-rattle"
test "$(command -v rattle-soroban)" = "$HOME/.local/bin/rattle-soroban"
test "$(stellar-rattle --version)" = "rattle-soroban ${TAG#v}"
# Inspect the extracted tools as well as the launcher. A compiler that
# starts can still bundle a helper built only for the maintainer's OS.
case $(uname -s) in
    Darwin)
        cache="$HOME/Library/Caches/rattle-soroban"
        for file in "$HOME/.local/bin/rattle-soroban" "$cache"/*/bin/* "$cache"/*/prover/elfuse; do
            if ! otool -arch arm64 -l "$file" | awk '
                $1 == "minos" { seen=1; if ($2 + 0 > 15) newer=1 }
                END { exit (!seen || newer) }
            '; then
                echo "${file##*/} must target macOS 15.0 or earlier." >&2
                exit 1
            fi
        done
        ;;
    Linux)
        cache="$HOME/.cache/rattle-soroban"
        for file in "$HOME/.local/bin/rattle-soroban" "$cache"/*/bin/* "$cache"/*/lib/* "$cache"/*/prover/rattle; do
            if ! readelf --version-info "$file" | awk '
                /Name: GLIBC_[0-9]/ {
                    sub(/.*Name: GLIBC_/, "")
                    split($1, version, /[.]/)
                    if (version[1] > 2 || (version[1] == 2 && version[2] > 39)) newer=1
                }
                END { exit newer }
            '; then
                echo "${file##*/} must be compatible with glibc 2.39." >&2
                exit 1
            fi
        done
        ;;
esac

stellar-rattle new "new contract"
cd "new contract"
stellar-rattle build --unverified
test -s out/unverified/contract.wasm
if [[ ${2:-} != --without-vm ]]; then
    stellar-rattle verify
    test ! -e out/contract.wasm
    stellar-rattle build
    cmp out/unverified/contract.wasm out/contract.wasm
fi

# Start with a separate home, an empty cache and the exact standalone
# quick start arguments. The build cannot find the earlier plugin.
export HOME="$work/standalone home" PATH="$root/release/tests/transport:/usr/bin:/bin"
mkdir -p "$HOME"
cd "$HOME"
bash -s -- --standalone < "$ASSETS/install.sh"
export PATH="$HOME/.local/bin:/usr/bin:/bin"
test "$(command -v rattle-soroban)" = "$HOME/.local/bin/rattle-soroban"
test ! -e "$HOME/.local/bin/stellar-rattle"
test "$(rattle-soroban --version)" = "rattle-soroban ${TAG#v}"
cp "$root/examples/hello-world/hello.rt" .
if [[ ${2:-} != --without-vm ]]; then
    rattle-soroban build hello.rt
    test -s out/hello.wasm
else
    rattle-soroban build hello.rt --unverified
    test -s out/unverified/hello.wasm
fi
echo 'Both the plugin and standalone installation ran in isolation.'
