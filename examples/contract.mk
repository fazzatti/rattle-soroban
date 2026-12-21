RATTLE ?= $(if $(shell command -v rattle-soroban),rattle-soroban,cargo run --quiet --locked --manifest-path ../../compiler/Cargo.toml --)
ID_FILE ?= out/contract-id.txt
.PHONY: build build-unverified inspect inspect-unverified deploy verify-deployed $(METHODS)

build:
	@set -e; for name in $(MODULES) $(CONTRACT); do \
		proof=out/proof; if [ "$$name" != "$(CONTRACT)" ]; then proof=out/proof-$$name; fi; \
		$(RATTLE) build "$$name.rt" --smt-dir "$$proof" $(if $(filter 1,$(VERBOSE)),--verbose); \
	done

build-unverified:
	@set -e; for name in $(MODULES) $(CONTRACT); do \
		$(RATTLE) build "$$name.rt" --unverified $(if $(filter 1,$(VERBOSE)),--verbose); \
	done

inspect:
	@stellar contract info interface --wasm out/$(CONTRACT).wasm

inspect-unverified:
	@stellar contract info interface --wasm out/unverified/$(CONTRACT).wasm

deploy: build
	@bash testnet.sh deploy

verify-deployed:
	@set -e; for name in $(MODULES) $(CONTRACT); do \
		proof=out/proof; id="$(ID_FILE)"; \
		if [ "$$name" != "$(CONTRACT)" ]; then proof=out/proof-$$name; id=out/$$name-id.txt; fi; \
		bash -c 'source ../testnet.sh; fetch_matching "$$@"' -- "$$name" "$$id"; \
		$(RATTLE) verify "$$proof/spec.json" "out/$$name.wasm" $(if $(filter 1,$(VERBOSE)),--verbose); \
	done

$(METHODS):
	@bash testnet.sh $@
