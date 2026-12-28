RATTLE ?= cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --
SDK_TOOLCHAIN ?= 1.96.0

.PHONY: build inspect demo replay

build:
	$(RATTLE) build pickup.rt --smt-dir out/proof -o out/pickup.wasm $(if $(filter 1,$(VERBOSE)),--verbose)

inspect:
	stellar contract info interface --wasm out/pickup.wasm

demo: build
	RATTLE_PICKUP_WASM="$(CURDIR)/out/pickup.wasm" CARGO_TARGET_DIR="$(CURDIR)/../../target/host" cargo +$(SDK_TOOLCHAIN) test --locked --manifest-path ../../compiler/tests/host/Cargo.toml --test examples pickup -- --nocapture

replay:
	$(RATTLE) verify out/proof/spec.json out/pickup.wasm
