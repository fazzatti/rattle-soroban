SDK_TOOLCHAIN ?= 1.96.0
RATTLE ?= cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --

.PHONY: build demo inspect replay

build:
	@bash ../build.sh pace out/proof "$(VERBOSE)" $(RATTLE)

demo:
	$(MAKE) -C ../.. test-sdk SDK_TOOLCHAIN="$(SDK_TOOLCHAIN)"

inspect:
	$(RATTLE) inspect-sdk out/pace.wasm --expect-spec out/sort.wasm --verbose

replay:
	$(RATTLE) verify out/proof/spec.json out/pace.wasm
