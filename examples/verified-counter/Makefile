RATTLE ?= cargo run --quiet --locked --manifest-path ../../Cargo.toml --
REPLAY = cargo run --quiet --locked --manifest-path Cargo.toml --

.PHONY: build test replay live

build:
	$(RATTLE) build counter.rt --verify --smt-dir out/proof -o out/counter.wasm

test: build
	node test.mjs out/counter.wasm
	cargo test --locked --manifest-path Cargo.toml

replay: build
	$(REPLAY) out/counter.wasm

live: build
	$(REPLAY) out/counter.wasm --live
