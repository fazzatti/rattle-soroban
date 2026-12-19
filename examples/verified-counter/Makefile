RATTLE ?= cargo run --quiet --locked --manifest-path ../../Cargo.toml --
PYTHON ?= $(or $(RATTLE_PYTHON),$(wildcard ../../.venv/bin/python),python3)

.PHONY: build test replay live

build:
	RATTLE_PYTHON="$(PYTHON)" $(RATTLE) build counter.rt --verify --smt-dir out/proof -o out/counter.wasm

test: build
	node test.mjs out/counter.wasm
	"$(PYTHON)" -B -m unittest discover -s testnet -bv

replay: build
	"$(PYTHON)" -B testnet/replay.py out/counter.wasm

live: build
	"$(PYTHON)" -B testnet/replay.py out/counter.wasm --live
