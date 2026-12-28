# Source from a resource suite after resolving its Rattle command.
# Compare the entry-point file at both ends. Keep host paths private.
rattle_resource_digest() {
    local path
    path=$(command -v "$1") || return 1
    shasum -a 256 < "$path" | cut -c 1-64
}

# Select the SDK toolchain and resolve generated lockfiles before this
# point. Reuse the CLI version when a runner also needs it for rustdoc.
rattle_begin_reference() {
    rattle_guest_manifest=$2
    rattle_stellar_version=$(python3 -B compiler/tests/parity/resources/build_info.py \
        start "$1" "$2" --stellar-version="${3:-}")
}

rattle_record_compiler() {
    local after
    after=$(rattle_resource_digest "$1") || return 1
    if [[ "$after" != "$rattle_initial_digest" ]]; then
        echo 'The compiler changed during the resource comparison. Rerun this suite.' >&2
        return 1
    fi
    if [[ -n $rattle_guest_manifest ]]; then
        python3 -B compiler/tests/parity/resources/build_info.py finish "$2" "$rattle_guest_manifest"
    fi
    printf '%s\n' "$after" > "$2/compiler.sha256"
}

# The delegate is shared workload input. Compiling it with the candidate
# compiler would also change the Rust measurement on each optimization.
rattle_build_delegate() {
    local target=$1 root=$2
    mkdir "$root/support"
    CARGO_TARGET_DIR="$target" stellar contract build --locked --optimize=true \
        --manifest-path compiler/tests/host/Cargo.toml --package support-delegate \
        --out-dir "$root/support"
    (cd "$root/support" && shasum -a 256 support_delegate.wasm > sha256.txt)
}

rattle_initial_digest=$(rattle_resource_digest "$compiler")
rattle_guest_manifest=
