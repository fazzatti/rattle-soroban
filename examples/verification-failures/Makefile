RATTLE ?= $(if $(shell command -v rattle-soroban),rattle-soroban,cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --)
EXAMPLE ?= wrong-increment

.PHONY: build build-unverified inspect

build:
	@$(RATTLE) build "$(EXAMPLE).rt" $(if $(filter 1,$(VERBOSE)),--verbose)

build-unverified:
	@$(RATTLE) build "$(EXAMPLE).rt" --unverified $(if $(filter 1,$(VERBOSE)),--verbose)

inspect:
	@stellar contract info interface --wasm "out/unverified/$(EXAMPLE).wasm"
