SDK_TOOLCHAIN ?= 1.96.0
RATTLE ?= cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --

.PHONY: build demo inspect replay

build:
	$(RATTLE) build pace.rt --smt-dir out/proof -o out/pace.wasm $(if $(filter 1,$(VERBOSE)),--verbose)

demo:
	$(MAKE) -C ../.. test-sdk SDK_TOOLCHAIN="$(SDK_TOOLCHAIN)"

inspect:
	$(RATTLE) inspect-sdk out/pace.wasm --expect-spec out/sort.wasm --verbose

replay:
	$(RATTLE) verify out/proof/spec.json out/pace.wasm
