.PHONY: compiler package test test-host test-sep41 test-plugin test-parity test-stellar test-ark test-release test-openzeppelin test-openzeppelin-clients test-integers test-conversions test-sdk test-sdk-workspace test-unicode prove-core coverage resources benchmark-strict replay-proofs verify-examples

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

test-parity: compiler
	@bash compiler/tests/parity/run.sh

test-unicode: compiler
	@bash compiler/tests/unicode/run.sh

test-sdk: compiler
	@bash compiler/tests/sdk/run.sh

test-conversions: compiler
	@bash compiler/tests/conversion_methods/run.sh

test-integers: compiler
	@bash compiler/tests/integer_methods/run.sh

prove-core:
	cargo test --locked --test compiler_proofs -- --nocapture --test-threads=1

test-sdk-workspace: compiler
	@bash compiler/tests/parity/stellar/workspace/run.sh

test-ark: compiler
	@bash compiler/tests/parity/stellar/ark/run.sh

test-stellar: compiler
	@bash compiler/tests/parity/stellar/run.sh

resources:
	@python3 -B compiler/tests/parity/resources/report.py

benchmark-strict:
	@bash compiler/tests/parity/resources/benchmark.sh

# Run after all annotated comparisons. Does not rebuild any guest.
replay-proofs:
	@python3 -B compiler/tests/parity/resources/replay.py

test-release:
	@python3 -B -m unittest discover -s examples/sep41 -p 'test_*.py'
	@python3 -B compiler/tests/parity/resources/test_replay.py
	@python3 -B compiler/tests/parity/resources/test_build_info.py
	@python3 -B compiler/tests/parity/resources/test_report.py
	@python3 -B compiler/tests/parity/resources/test_fees.py
	@python3 -B compiler/tests/parity/resources/test_wasm_memory.py
	@python3 -B compiler/tests/parity/resources/test_uploads.py
	@python3 -B compiler/tests/parity/resources/rpc/test_summary.py
	@python3 release/tests/guides.py
	@python3 -B -m unittest release.tests.test_marketplace release.tests.test_example_build
	@python3 -B compiler/tests/prover_bootstrap.py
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
	cargo llvm-cov --locked --no-fail-fast --show-missing-lines \
		--fail-under-lines 100 --fail-under-functions 100 \
		--fail-uncovered-lines 0 --fail-uncovered-functions 0 -- --test-threads=1
