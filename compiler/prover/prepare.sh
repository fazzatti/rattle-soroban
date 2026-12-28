#!/usr/bin/env bash
# Prepare the pinned compiler resources once, at compiler build time.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."
target=${CARGO_TARGET_DIR:-target}
mkdir -p "$target"
target=$(cd "$target" && pwd)
work=$(mktemp -d "$target/.prover.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
out=$work/prover
mkdir "$out"

fetch() {
    local file=$1 url=$2 hash=$3
    if [[ -n ${RATTLE_DOWNLOADS:-} ]]; then
        cp "$RATTLE_DOWNLOADS/$file" "$work/$file"
    else
        curl --fail --location --retry 3 --output "$work/$file" "$url"
    fi
    (cd "$work" && echo "$hash  $file" | shasum -a 256 -c -)
}

case "$(uname -sm)" in
    'Darwin arm64')
        # Apple Silicon uses a short-lived runner for the upstream Linux ELF.
        rev=560f954fac94912669171008d0d6b018b81b4760
        fetch elfuse.tar.gz "https://codeload.github.com/sysprog21/elfuse/tar.gz/$rev" \
            55a37da99e219ed47412729314d488b535d3044658056be21fc9255b74defd24
        mkdir "$work/elfuse"
        tar -xzf "$work/elfuse.tar.gz" -C "$work/elfuse" --strip-components 1
        patch -s -d "$work/elfuse" -p1 < "$here/elfuse.patch"
        objcopy=${OBJCOPY:-$(rustc --print sysroot)/lib/rustlib/aarch64-apple-darwin/bin/llvm-objcopy}
        if [[ ! -x $objcopy ]]; then
            echo "Install rustup component llvm-tools-preview or set OBJCOPY to llvm-objcopy." >&2
            exit 1
        fi
        # The pinned launcher uses Hypervisor APIs introduced in macOS 15.
        # Keep its minimum independent of the version on the build Mac.
        MACOSX_DEPLOYMENT_TARGET=15.0 make -s -C "$work/elfuse" -j4 elfuse \
            HOOK_INSTALLER=true OBJCOPY="$objcopy" VERSION="$rev"
        cp "$work/elfuse/build/elfuse" "$out/"
        cp "$work/elfuse/LICENSE" "$out/elfuse-LICENSE"
        cp "$here/elfuse.patch" "$out/"
        echo "elfuse $rev, Apache-2.0. Modified for Rattle. See elfuse.patch." > "$out/elfuse-NOTICE"
        ;;
    'Linux x86_64') ;;
    *) echo "Supported compiler hosts are Apple Silicon macOS and x86-64 Linux." >&2; exit 1 ;;
esac

archive=rattle-x86_64-linux.tar.zst
url="https://github.com/mikamika06/rattleup/releases/download/rattle-3237c1496/$archive"
release=rattle-soroban-macos-arm64
missing=false
if [[ -n ${RATTLE_DOWNLOADS:-} ]]; then
    if [[ ! -f $RATTLE_DOWNLOADS/$archive && -f $RATTLE_DOWNLOADS/$release ]]; then
        missing=true
    else
        cp "$RATTLE_DOWNLOADS/$archive" "$work/$archive"
    fi
elif status=$(curl --fail --location --retry 3 --output "$work/$archive" \
    --write-out '%{http_code}' "$url"); then
    :
elif [[ $status == 404 || $status == 410 ]]; then
    missing=true
else
    echo "Unable to fetch the pinned Rattle archive (HTTP $status)." >&2
    exit 1
fi

if $missing; then
    echo 'Pinned rattleup archive unavailable. Recovering the same prover from Rattle Soroban v0.2.0.' >&2
    if [[ -n ${RATTLE_DOWNLOADS:-} ]]; then
        cp "$RATTLE_DOWNLOADS/$release" "$work/$release"
    else
        curl --fail --location --retry 3 --output "$work/$release" \
            "https://github.com/fazzatti/rattle-soroban/releases/download/v0.2.0/$release"
    fi
    python3 -B "$here/bootstrap.py" "$work/$release" "$out"
else
    (cd "$work" && echo "71fce15c5c67b74e81a5236d9e5d1a3018adb6ad7244cd82bafa6cd810b3d78f  $archive" | shasum -a 256 -c -)
    tar -xf "$work/$archive" -C "$work"
    cd "$work/rattle-x86_64-linux"
    cp -R LICENSE NOTICE notices UPSTREAM_COMMIT bin/rattle "$out/"

    # A Rattle library needs the core contracts and checked logic. The Linux
    # executable backend and its verdict inputs are never used for Soroban.
    bin=bazel-out/k8-fastbuild/bin
    mkdir -p "$out/$bin/bazel" "$out/$bin/library/core"
    sed '/^--interface$/,$d' toolchain/steps/theorem.args > "$out/theorem.args"
    cd toolchain/root
    cp -R antt external logic "$out/"
    cp -R "$bin/bazel/checked_logic" "$bin/bazel/logic.hashes" "$out/$bin/bazel/"
    cp "$bin/library/core"/core.contracts* "$bin/library/core/core.rti" "$out/$bin/library/core/"
fi
cd "$out"
test "$(cat UPSTREAM_COMMIT)" = 3237c1496bb7566637d2bacf51c67d8c984d4e56
echo 'f33002fbf311d44a0c1d4df229dbcbed5bdb06e401a992fb12f615fdc35747e0  rattle' | shasum -a 256 -c -
test -x rattle
test -s theorem.args
test -s bazel-out/k8-fastbuild/bin/bazel/logic.hashes
test -s bazel-out/k8-fastbuild/bin/library/core/core.rti
touch "$out/ready"
if [[ -d "$target/prover" ]]; then mv "$target/prover" "$work/previous"; fi
mv "$out" "$target/prover"
