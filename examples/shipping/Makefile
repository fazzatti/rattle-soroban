RATTLE ?= cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --
SDK_TOOLCHAIN ?= 1.96.0

.PHONY: build inspect demo replay

build:
	@bash ../build.sh shipping out/proof "$(VERBOSE)" $(RATTLE)

inspect:
	stellar contract info interface --wasm out/shipping.wasm

demo: build
	RATTLE_SHIPPING_WASM="$(CURDIR)/out/shipping.wasm" CARGO_TARGET_DIR="$(CURDIR)/../../target/host" cargo +$(SDK_TOOLCHAIN) test --locked --manifest-path ../../compiler/tests/host/Cargo.toml --test examples shipping -- --nocapture

replay:
	$(RATTLE) verify out/proof/spec.json out/shipping.wasm
