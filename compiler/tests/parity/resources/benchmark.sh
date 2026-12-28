#!/usr/bin/env bash
# Measure only after each runner has freshly published its checked outputs.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
export SDK_TOOLCHAIN="${SDK_TOOLCHAIN:-1.96.0}"
runner=${MAKE:-make}
if [[ ${CARGO_NET_OFFLINE:-} == true ]]; then
    # Cargo's offline flag alone does not cover the two source downloaders.
    export STELLAR_EXAMPLES="${STELLAR_EXAMPLES:-$PWD/target/stellar/sources}"
    if [[ ! -d "$STELLAR_EXAMPLES" ]]; then
        echo 'Offline benchmarks require the pinned STELLAR_EXAMPLES source directory.' >&2
        exit 1
    fi
    if [[ -z ${RATTLE_DOWNLOADS:-} ]] && ! "$runner" -q target/prover/ready; then
        echo 'Set RATTLE_DOWNLOADS to the pinned inputs for offline prover preparation.' >&2
        exit 1
    fi
fi

set --
if [[ -n ${BENCHMARK_BEFORE:-} ]]; then
    if [[ ! -f "$BENCHMARK_BEFORE/manifest.json" ]]; then
        echo 'BENCHMARK_BEFORE must name a completed invocation report directory.' >&2
        exit 1
    fi
    set -- --before "$BENCHMARK_BEFORE"
fi
if [[ -n ${BENCHMARK_OUT:-} ]]; then
    out=$BENCHMARK_OUT
    mkdir -p "$(dirname "$out")"
    mkdir "$out"
else
    mkdir -p target/resources
    out=$(mktemp -d target/resources/strict.XXXXXXXX)
fi
printf 'Benchmark directory: %s\n' "$out"
"$runner" -j1 test-parity test-stellar test-sdk test-integers test-conversions

tools=compiler/tests/parity/resources
status=0
python3 -B "$tools/report.py" --check-budget --require-build-info --out "$out/calls" "$@" || {
    status=$?
    # A budget miss retains complete evidence. An invalid comparison does not.
    [[ -f "$out/calls/manifest.json" ]] || exit "$status"
}
python3 -B "$tools/uploads.py" "$out/calls" --out "$out/uploads" "$@"
exit "$status"
