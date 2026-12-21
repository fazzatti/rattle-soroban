#!/usr/bin/env bash
# Unpack the release tools into a new, isolated runner directory. The hashes
# are the release asset digests published by each upstream GitHub repository.
set -euo pipefail
tools=${1:?Supply an absolute path for the temporary tools directory.}
[[ $tools == /* ]] || { echo 'The tools path must be absolute.' >&2; exit 1; }
mkdir "$tools" "$tools/bin" "$tools/lib"
case $(uname -sm) in
    'Darwin arm64')
        target=aarch64-apple-darwin
        stellar_sha=e3934674dbc787e9800f1a117b10184624eb54ba8c664407b848f81875d6c2da
        z3=arm64-osx-13.7.6
        z3_sha=8bb3439772cafd75240d61abf255e89122850bab93563d1283b048359ab4e88f
        library=libz3.dylib
        ;;
    'Linux x86_64')
        target=x86_64-unknown-linux-gnu
        stellar_sha=3b63e324c205273d06bced9a629b8b797b39bd160c75badfc261cebf0fcba67b
        z3=x64-glibc-2.39
        z3_sha=a41b690e89c343931471506cdc6d957b6044a200fd2d240cc017432afdff7d3e
        library=libz3.so
        ;;
    *) echo 'Unsupported release host.' >&2; exit 1 ;;
esac

download() {
    local file=$1 url=$2 sha=$3
    if [[ -n ${RATTLE_DOWNLOADS:-} ]]; then
        cp "$RATTLE_DOWNLOADS/$file" "$tools/$file"
    else
        curl --fail --silent --show-error --location --retry 3 --proto '=https' \
            "https://github.com/$url/$file" -o "$tools/$file"
    fi
    (cd "$tools" && printf '%s  %s\n' "$sha" "$file" | shasum -a 256 -c -)
}

if [[ $library == libz3.so ]]; then
    coverage=cargo-llvm-cov-x86_64-unknown-linux-gnu.tar.gz
    download "$coverage" taiki-e/cargo-llvm-cov/releases/download/v0.6.17 \
        070c98c1b6093aa8ce1ecf66bae64c41ca2488b0e86fb68224f88067059ae114
    tar -xzf "$tools/$coverage" -C "$tools/bin" cargo-llvm-cov
fi

# The editor only needs the coverage tool on the Linux runner.
if [[ ${2:-} == --coverage-only ]]; then
    [[ -x $tools/bin/cargo-llvm-cov ]] || { echo 'Coverage tools require Linux x86-64.' >&2; exit 1; }
    if [[ -n ${GITHUB_PATH:-} ]]; then echo "$tools/bin" >> "$GITHUB_PATH"; fi
    exit 0
fi

stellar="stellar-cli-30.1.0-$target.tar.gz"
download "$stellar" stellar/stellar-cli/releases/download/v30.1.0 "$stellar_sha"
tar -xzf "$tools/$stellar" -C "$tools/bin" stellar
archive="z3-4.15.4-$z3"
download "$archive.zip" Z3Prover/z3/releases/download/z3-4.15.4 "$z3_sha"
unzip -qj "$tools/$archive.zip" "$archive/bin/$library" "$archive/LICENSE.txt" -d "$tools/lib"

if [[ $library == libz3.dylib ]]; then
    # Use a unique absolute install name during the build. Packaging changes
    # the compiler to load its own adjacent copy, independent of this path.
    install_name_tool -id "$tools/lib/$library" "$tools/lib/$library"
    codesign --force --sign - "$tools/lib/$library"
else
    soname=$(readelf -d "$tools/lib/$library" | awk -F'[][]' '/SONAME/{print $2}')
    if [[ $soname == libz3.so.* ]]; then ln -s "$library" "$tools/lib/$soname"; fi
    printf 'LD_LIBRARY_PATH=%s/lib\n' "$tools" >> "$tools/env"
fi
cat >> "$tools/env" <<ENV
Z3_NO_PKG_CONFIG=1
Z3_SYS_Z3_VERSION=4.15.4
Z3_LIBRARY_PATH_OVERRIDE=$tools/lib
Z3_LICENSE_FILE=$tools/lib/LICENSE.txt
ENV
if [[ -n ${GITHUB_ENV:-} ]]; then
    cat "$tools/env" >> "$GITHUB_ENV"
    echo "$tools/bin" >> "$GITHUB_PATH"
fi
"$tools/bin/stellar" --version
