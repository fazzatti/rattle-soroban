# Build the compiler and check its public interfaces.
.PHONY: compiler package test test-host test-sep41 test-plugin test-unicode prove-core test-release verify-examples coverage

compiler: target/prover/ready
	cargo build --locked

target/prover/ready: compiler/prover/prepare.sh compiler/prover/bootstrap.py compiler/prover/elfuse.patch
	bash compiler/prover/prepare.sh

package: target/prover/ready
	bash compiler/prover/package.sh
	bash compiler/tests/package.sh

test: target/prover/ready
	cargo test --locked -- --test-threads=1

# The SDK test host has its own lockfile and newer Rust requirements.
test-host:
	@bash compiler/tests/host.sh

verify-examples: compiler
	@python3 -B compiler/tests/verify_examples.py

test-sep41: compiler
	@bash compiler/tests/sep41.sh

test-plugin: compiler
	@bash plugin/tests/run.sh

test-unicode: compiler
	@bash compiler/tests/unicode/run.sh

prove-core:
	cargo test --locked --test compiler_proofs -- --nocapture --test-threads=1

test-release:
	@python3 -B compiler/tests/test_replay_proofs.py
	@python3 -B release/tests/guides.py
	@python3 -B -m unittest release.tests.test_marketplace release.tests.test_example_build
	@python3 -B compiler/tests/prover_bootstrap.py
	@bash release/tests/installer.sh
	@bash release/tests/publish.sh

coverage: target/prover/ready
	@mkdir -p target/llvm-cov-target
	@test -e target/llvm-cov-target/prover || ln -s ../prover target/llvm-cov-target/prover
	@test target/llvm-cov-target/prover -ef target/prover || \
		{ echo 'Move the stale target/llvm-cov-target/prover aside before running coverage.' >&2; exit 1; }
	cargo llvm-cov --locked --no-fail-fast --show-missing-lines \
		--fail-under-lines 100 --fail-under-functions 100 \
		--fail-uncovered-lines 0 --fail-uncovered-functions 0 -- --test-threads=1
