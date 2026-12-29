RATTLE ?= cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --
SDK_TOOLCHAIN ?= 1.96.0

.PHONY: build inspect demo replay

build:
	@bash ../build.sh credits out/proof "$(VERBOSE)" $(RATTLE)

inspect:
	stellar contract info interface --wasm out/credits.wasm

demo: build
	RATTLE_CREDITS_WASM="$(CURDIR)/out/credits.wasm" CARGO_TARGET_DIR="$(CURDIR)/../../target/host" cargo +$(SDK_TOOLCHAIN) test --locked --manifest-path ../../compiler/tests/host/Cargo.toml --test examples credits -- --nocapture

replay:
	$(RATTLE) verify out/proof/spec.json out/credits.wasm
