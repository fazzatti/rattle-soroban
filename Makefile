.PHONY: compiler package test

compiler: target/prover/ready
	cargo build --locked

target/prover/ready: compiler/prover/prepare.sh compiler/prover/elfuse.patch
	bash compiler/prover/prepare.sh

package: target/prover/ready
	bash compiler/prover/package.sh
	bash compiler/tests/package.sh

test: target/prover/ready
	cargo test --locked -- --test-threads=2
