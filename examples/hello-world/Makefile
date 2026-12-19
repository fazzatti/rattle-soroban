RATTLE ?= cargo run --quiet --locked --manifest-path ../../Cargo.toml --

.PHONY: build test

build:
	$(RATTLE) build hello.rt -o out/hello.wasm

test: build
	node test.mjs out/hello.wasm
