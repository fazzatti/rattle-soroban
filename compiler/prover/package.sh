#!/usr/bin/env bash
# Assemble one executable for the build host.
set -euo pipefail
cd "$(dirname "$0")/../.."
host=$(uname -sm)
case "$host" in
    'Darwin arm64') ;;
    'Linux x86_64') getconf GNU_LIBC_VERSION >/dev/null || { echo "Linux packaging requires glibc." >&2; exit 1; } ;;
    *) echo "Package on x86-64 Linux or Apple Silicon macOS." >&2; exit 1 ;;
esac
cargo build --release --locked
work=$(mktemp -d "$PWD/target/.bundle.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
app=$work/app
bin=$app/bin
mkdir -p "$bin" target/dist
cp LICENSE "$app/"
cp -R compiler/src/soroban/stdlib "$app/soroban-stdlib"
# Keep the bundled third-party terms with each extracted version.
mkdir -p "$app/notices"
cargo tree --locked --offline --prefix none --edges normal,build --format '{p} [{l}] {r}' |
    sed '1d' | LC_ALL=C sort -u > "$app/notices/compiler-dependencies.txt"
if [[ -n ${RATTLE_NOTICES:-} ]]; then
    cp -R "$RATTLE_NOTICES" "$app/notices/dependencies"
fi
cp target/release/rattle-soroban "$bin/"
cp "$(command -v stellar)" "$bin/stellar"
"$bin/stellar" --version > "$app/stellar-version"
cp target/prover/LICENSE "$app/stellar-Apache-2.0"

# ldd resolves transitive dependencies as well as the executable's direct
# imports. Keep the host's glibc and dynamic loader together.
linux_libraries() {
    local program name arrow path package notice
    mkdir "$app/lib"
    getconf GNU_LIBC_VERSION > "$app/glibc-version"
    for program in "$bin/rattle-soroban" "$bin/stellar"; do
        LC_ALL=C ldd "$program" > "$work/dependencies"
        while read -r name arrow path; do
            [[ $arrow == '=>' ]] || continue
            case "$name" in
                libc.so.6|libm.so.6|libdl.so.2|libpthread.so.0|librt.so.1|libresolv.so.2|libutil.so.1) continue ;;
            esac
            path=${path% \(0x*}
            if [[ $name == */* || $path != /* || ! -f $path ]]; then
                echo "Cannot package $name for $program. Check ldd output." >&2
                exit 1
            fi
            if [[ -f $app/lib/$name ]]; then
                cmp -s "$path" "$app/lib/$name" || { echo "Conflicting versions of $name." >&2; exit 1; }
                continue
            fi
            cp -L "$path" "$app/lib/$name"
            if command -v dpkg-query >/dev/null; then
                package=$(dpkg-query -S "$(readlink -f "$path")" 2>/dev/null | cut -d: -f1 || :)
                notice=/usr/share/doc/$package/copyright
                if [[ -f $notice ]]; then cp "$notice" "$app/notices/$name"; fi
            fi
        done < "$work/dependencies"
    done
    compgen -G "$app/lib/libz3.so*" >/dev/null || { echo "Expected a shared Z3 library." >&2; exit 1; }
}

if [[ $host == 'Darwin arm64' ]]; then
    z3=$(otool -L "$bin/rattle-soroban" | sed -n 's/^[[:space:]]*\(.*libz3[^/]*\.dylib\) (compatibility version.*/\1/p')
    cp "$z3" "$bin/libz3.dylib"
    install_name_tool -change "$z3" '@loader_path/libz3.dylib' "$bin/rattle-soroban"
    codesign -f -s - "$bin/rattle-soroban"
else
    linux_libraries
fi

prefix=$(pkg-config --variable=prefix z3 || :)
for notice in "${Z3_LICENSE_FILE:-}" "$prefix/LICENSE.txt" "$prefix/share/doc/z3/LICENSE.txt" "$app"/notices/libz3.so*; do
    if [[ -f $notice ]]; then cp "$notice" "$app/z3-LICENSE"; break; fi
done
if [[ ! -s $app/z3-LICENSE ]]; then
    echo "Set Z3_LICENSE_FILE to the license for your installed copy of Z3." >&2
    exit 1
fi

# Package the prepared prover directly. A second staging copy costs
# several hundred MiB and can outlive the build after an interruption.
COPYFILE_DISABLE=1 tar -czf "$work/app.tar.gz" -C "$app" . -C "$PWD/target" ./prover
export BUNDLE_PATH="$work/app.tar.gz"
export BUNDLE_ID
BUNDLE_ID=$(shasum -a 256 "$BUNDLE_PATH" | cut -d' ' -f1)
rustc --edition=2021 -C opt-level=s compiler/prover/launcher.rs -o "$work/rattle-soroban"
mv "$work/rattle-soroban" target/dist/
ls -lh target/dist/rattle-soroban
