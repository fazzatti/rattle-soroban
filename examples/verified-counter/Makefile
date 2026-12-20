RATTLE ?= $(if $(shell command -v rattle-soroban),rattle-soroban,cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --)

.PHONY: build build-unverified deploy get increment restricted_get restricted_increment inspect inspect-unverified

build:
	@$(RATTLE) build counter.rt --smt-dir out/proof $(if $(filter 1,$(VERBOSE)),--verbose)

build-unverified:
	@$(RATTLE) build counter.rt --unverified $(if $(filter 1,$(VERBOSE)),--verbose)

deploy: build
	@bash testnet.sh deploy

get increment restricted_get restricted_increment:
	@bash testnet.sh $@

inspect:
	@stellar contract info interface --wasm out/counter.wasm

inspect-unverified:
	@stellar contract info interface --wasm out/unverified/counter.wasm
