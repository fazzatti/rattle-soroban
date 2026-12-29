RATTLE ?= cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --
SDK_TOOLCHAIN ?= 1.96.0

.PHONY: build inspect demo replay

build:
	@bash ../build.sh pickup out/proof "$(VERBOSE)" $(RATTLE)

inspect:
	stellar contract info interface --wasm out/pickup.wasm

demo: build
	RATTLE_PICKUP_WASM="$(CURDIR)/out/pickup.wasm" CARGO_TARGET_DIR="$(CURDIR)/../../target/host" cargo +$(SDK_TOOLCHAIN) test --locked --manifest-path ../../compiler/tests/host/Cargo.toml --test examples pickup -- --nocapture

replay:
	$(RATTLE) verify out/proof/spec.json out/pickup.wasm
