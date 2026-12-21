.PHONY: compiler package test test-host test-plugin test-parity test-stellar test-release test-openzeppelin test-openzeppelin-clients coverage

compiler: target/prover/ready
	cargo build --locked

target/prover/ready: compiler/prover/prepare.sh compiler/prover/elfuse.patch
	bash compiler/prover/prepare.sh

package: target/prover/ready
	bash compiler/prover/package.sh
	bash compiler/tests/package.sh

test: target/prover/ready
	cargo test --locked -- --test-threads=1

# The SDK test host has its own lockfile and newer Rust requirements.
test-host:
	@bash compiler/tests/host.sh

test-plugin: compiler
	@bash plugin/tests/run.sh

test-parity: compiler
	@bash compiler/tests/parity/run.sh

test-stellar: compiler
	@bash compiler/tests/parity/stellar/run.sh

test-release:
	@python3 release/tests/guides.py
	@python3 -B -m unittest release.tests.test_marketplace
	@bash release/tests/installer.sh
	@bash release/tests/publish.sh

test-openzeppelin: compiler
	@bash compiler/tests/openzeppelin.sh ports

test-openzeppelin-clients: target/prover/ready
	@bash compiler/tests/openzeppelin.sh clients

coverage: target/prover/ready
	@mkdir -p target/llvm-cov-target
	@test -e target/llvm-cov-target/prover || ln -s ../prover target/llvm-cov-target/prover
	@test target/llvm-cov-target/prover -ef target/prover || \
		{ echo 'Move the stale target/llvm-cov-target/prover aside before running coverage.' >&2; exit 1; }
	cargo llvm-cov --locked --show-missing-lines --fail-under-lines 100 --fail-under-functions 100 -- --test-threads=1
