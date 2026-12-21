#!/usr/bin/env bash
# A GitHub release includes this installer with the tag and hashes of the
# exact binaries and plugin that passed the release checks.
set -euo pipefail
tag='@TAG@'
usage() {
    cat <<'HELP'
Usage: bash install.sh [--standalone] [--bin-dir <directory>]

Install the Stellar CLI plugin and its matching compiler.

  --standalone           Install only rattle-soroban. No Stellar CLI required.
  --bin-dir <directory>  Choose where to install. Defaults to ~/.local/bin.
  -h, --help             Show this help without downloading anything.
HELP
}
die() { printf '%s\n' "$*" >&2; exit 1; }
invalid() { usage >&2; exit 1; }
plugin=true
bin=
while [[ $# -gt 0 ]]; do
    case $1 in
        -h|--help) usage; exit 0 ;;
        --standalone) $plugin || invalid; plugin=false ;;
        --bin-dir)
            [[ -z $bin && -n ${2:-} && $2 != -* ]] || invalid
            bin=$2
            shift ;;
        *) invalid ;;
    esac
    shift
done
bin=${bin:-${HOME:?Set HOME or pass --bin-dir}/.local/bin}

[[ $tag == v* ]] || die 'Use the install.sh asset from a published GitHub release.'
case $(uname -sm) in
    'Darwin arm64') platform=macos-arm64; sha='@MACOS_SHA@' ;;
    'Linux x86_64') platform=linux-x86_64; sha='@LINUX_SHA@' ;;
    *) die 'Unsupported platform. Choose Apple Silicon macOS or x86-64 Linux with glibc and AVX2.' ;;
esac
[[ $bin == /* ]] || bin=$PWD/$bin
mkdir -p "$bin"
tools=(rattle-soroban)
if $plugin; then tools+=(stellar-rattle); fi
for tool in "${tools[@]}"; do
    if [[ -e $bin/$tool || -L $bin/$tool ]]; then
        die "$bin/$tool already exists. Choose a new directory with --bin-dir."
    fi
done
stage=$(mktemp -d "$bin/.rattle.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
base=https://github.com/fazzatti/rattle-soroban/releases/download/$tag
fetch() {
    local name=$1 file=$2 expected=$3 actual
    curl --disable --fail --silent --show-error --location --retry 3 \
        --proto '=https' --proto-redir '=https' \
        --output "$stage/$file" "$base/$name"
    if command -v sha256sum >/dev/null; then
        actual=$(cd "$stage" && sha256sum "$file")
    else
        actual=$(cd "$stage" && shasum -a 256 "$file")
    fi
    [[ ${actual%% *} == "$expected" ]] || die "Checksum mismatch for $name. Nothing installed."
}
fetch "rattle-soroban-$platform" rattle-soroban "$sha"
if $plugin; then fetch stellar-rattle stellar-rattle '@PLUGIN_SHA@'; fi
for tool in "${tools[@]}"; do chmod 755 "$stage/$tool"; done
# Hard links into the same directory give each tool no-replace semantics.
ln "$stage/rattle-soroban" "$bin/rattle-soroban"
if $plugin && ! ln "$stage/stellar-rattle" "$bin/stellar-rattle"; then
    if [[ "$stage/rattle-soroban" -ef "$bin/rattle-soroban" ]]; then
        rm -f "$bin/rattle-soroban"
    fi
    die 'Could not install the plugin. Check the destination and try again.'
fi
printf 'Installed %s in %s (%s)\n' "$tag" "$bin" "${tools[*]}"
case ":$PATH:" in
    *":$bin:"*) ;;
    *) printf 'Add the directory to your PATH with\n  export PATH=%q:$PATH\n' "$bin" ;;
esac
if $plugin; then
    printf 'Try stellar rattle --version.\n'
else
    printf 'Try rattle-soroban --version.\n'
fi
