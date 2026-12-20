RATTLE ?= $(if $(shell command -v rattle-soroban),rattle-soroban,cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --)

.PHONY: build build-unverified deploy hello inspect

build: build-unverified

build-unverified:
	@$(RATTLE) build hello.rt --unverified -o out/hello.wasm $(if $(filter 1,$(VERBOSE)),--verbose)

deploy: build
	@bash testnet.sh deploy

hello:
	@bash testnet.sh hello

inspect:
	@stellar contract info interface --wasm out/hello.wasm
