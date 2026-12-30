# Build and test the VS Code extension

Use Node.js 22 or 24 with npm, `tar`, Rust 1.88 with rustup and the
`wasm32-unknown-unknown` Rust target. The editor builds the compiler’s
front end without the optimizer, Z3 or the Rattle proof runtime.

## Build the VSIX

From the repository root, run the following commands.

```sh
cd editor
rustup target add wasm32-unknown-unknown
npm ci --ignore-scripts
npm run package
```

The build reads the SDK, SDK macros and Soroban environment sources from
Cargo's archive cache. If an archive is missing, it downloads that archive
from crates.io. The [source bundler](../scripts/sources.mjs) checks each
SHA-256 against the [parity lockfile](../../compiler/tests/parity/Cargo.lock)
and indexes the definitions in the original Rust files. With cached archives
and build dependencies, use `CARGO_NET_OFFLINE=true npm run package`.

The result is `target/rattle-soroban.vsix` at the repository root.
Select **Extensions: Install from VSIX** in VS Code to use the package.
For a disposable installation, run the host test below instead.

### Inspect the package

`npm run package` builds the client and server, then [stages the files](../scripts/package.mjs)
listed in [package.json](../package.json). The installed manifest keeps
the VS Code contributions and links to the bundled MIT license. npm
scripts, dependency lists and build settings stay in the source checkout.
The client is readable JavaScript. It talks to the worker over a message
port. Only the manual verifier needs to start a separate process.

From the repository root, run the local check with Python 3.9 or later.

```sh
python3 release/marketplace.py check target/rattle-soroban.vsix
```

The check reads the archive, compares both manifests and the payload
with the build, and prints the VSIX SHA-256. It runs offline. Marketplace
review is separate.

### Check the icons

The [Marketplace logo](../assets/icon.png) is a 512 × 512 PNG. Its
[vector source](../assets/icon.svg) pairs the R with a separate Stellar badge.
The [light](../assets/rattle-light.svg) and [dark](../assets/rattle-dark.svg)
file icons use the same letter on a 16 × 16 grid. The light version uses
blue and mint gradients. The dark version uses brighter solid colors. Keep
the angled join where the check mark forms the leg of the R.

The badge uses the two black monogram paths from the 2026
[Stellar logo pack](https://stellar.org/brand-resources), in
`SDF Logo Final Black RGB.svg`. Keep the mark’s proportions, color and
separation from the R. See the [Stellar brand policy](https://stellar.org/brand-policy).

Open `counter.rt` in VS Code with the **Seti** file icon theme. Check the
Explorer and tab in both a light and a dark color theme. The R should
stay legible beside the filename. In Extensions, check the Stellar mark
appears in a white circle at the upper right of the R. The [package tests](package.test.mjs)
check the language association, artwork, file list and PNG dimensions. The host
test reads the three assets from the installed VSIX.

## Test the editor

The [proof server tests](../server/tests/proofs.rs) exercise hints,
completion, typed explanations, suggested edits and named call navigation.
The [client tests](verify.test.mjs) check exact command arguments, baseline
selection and error handling. The [extension-host scenario](host/run.cjs)
checks the packaged commands. See [proof review](../README.md#check-a-proof)
for a manual acceptance run with the local compiler.

Run these commands from `editor/`. Package again before a host test if
you change the extension.

```sh
npm test
npm run package
npm run test:host
```

- `npm test` runs the [Rust protocol tests](../server/tests/), builds
  the Wasm server and exercises the TextMate grammar, worker and
  verification command. The [corpus test](../server/tests/corpus.rs)
  queries every identifier in the examples, compiler fixtures and parity
  contracts. It also checks that each rule in the examples has exactly one
  explanation attached to its own declaration. The [SDK checks](../server/tests/catalog.rs) compare completion,
  hover and signature help with the catalog. Worker tests check each SDK
  method's definition against the bundled source index.
- `npm run test:host` installs the VSIX into a temporary profile. It opens
  the counter and vault, follows **Go to Definition** into read-only Rust
  source and returns to the contract. It checks typed completions, imports,
  macros, storage, token calls, group navigation, condition hints and
  independent folding of groups and methods. It also checks **Verify**
  links, stale document versions and mismatched files. It removes the profile
  on exit. Linux needs a display, such as
  `xvfb-run -a npm run test:host`.
- To use a local VS Code installation, set `VSCODE_EXECUTABLE_PATH` to the
  desktop executable. Otherwise the test downloads a copy to
  `editor/.vscode-test/`. Set `VSCODE_TEST_VERSION=1.110.0` to test the
  minimum supported version.
- To include the real proof engine, set `RATTLE_TEST_COMPILER` to the
  absolute path of a `rattle-soroban` build with named conditions and
  `verify --function`. It checks both `read_count` bindings in the counter
  and rejects the incorrect increment. In a mixed contract it invokes each
  method’s CodeLens, then verifies the entire file. The passing method succeeds,
  the bad method and full contract fail, and no Wasm is written. The test
  reads the themed output after each command and checks for stale results
  and terminal escapes. The [grammar tests](grammar.test.mjs) check how the
  theme distinguishes passed, failed and undecided conditions.

The [hint tests](../server/tests/condition_hints.rs) check all seven clauses in
`increment`, numeric boundaries, ordered effects and incomplete edits.
The [group tests](../server/tests/condition_groups.rs) follow an argument
from `apply` to its declaration and load the rewards example directly from
the [language guide](../../compiler/soroban.md#combine-shared-rules-with-a-local-guarantee).
[Worker tests](worker.test.mjs) check the end-of-line hints for a function,
a group and a single rule in the counter. They also check multiline loops
in the RWA contract. [Client tests](conditions.test.mjs) check the three
display modes, split editors, stale replies and restart.
These run without a native prover.

### Native server

The same Rust server can speak LSP over standard input and output.
It accepts full document updates and UTF-16 positions. Other editors
can start it with the following command from `editor/`.

```sh
cargo run --quiet --locked --manifest-path server/Cargo.toml
```

The VSIX runs the Wasm build in a worker thread. Both transports use
the same request handler. VS Code supplies `initializationOptions.sdkLocations`
and serves `rattle-sdk:` documents. Clients without this provider still get
local definitions and offline hover help. Queries use a file-local index that tolerates
incomplete input. Compiler diagnostics use the current buffer and do
not run proofs. Completions are suggestions, especially when a type is
missing or an expression is incomplete.

To measure native Rust coverage, install `cargo-llvm-cov` and
`llvm-tools-preview` for the active toolchain. Run from `editor/server/`.

```sh
cargo llvm-cov --locked --ignore-filename-regex '/compiler/src/' --fail-under-lines 100 --fail-under-functions 100
```

The native tests compile the same [message bridge](../server/src/wasm.rs)
that the Wasm build exports. They check buffer identity, reply length and
reuse after an invalid request or a notification. The
[worker tests](worker.test.mjs) also call the built Wasm directly. A
malformed frame must clear the previous proof action and leave the server
ready for the next request. LLVM counts native Rust execution. The
[method tables](../server/src/intrinsics.rs) contain only constant data.
The [compiler suite](../../compiler/tests/#compiler-coverage) measures
the shared front end.

After building, run `npm run test:client-coverage` from `editor/` with
Node 24 on Linux or macOS. This separate gate requires 100% line, function
and branch coverage of the JavaScript in [src](../src/). Its [host
fixture](extension.test.mjs) supplies VS Code interfaces and uses the
actual JSON-RPC ports, SDK source files and language server Wasm. It
exercises stale diagnostics, server restarts, folding and workspace trust.
The [command tests](proof-actions.test.mjs) control when a file changes,
a picker returns or a late result arrives. They also exercise cancelled
and mismatched comparisons, including cancellation racing a successful
process exit. The installed extension test checks that an actual edit clears
the previous proof in the output channel.

### Refresh the offline SDK reference

The [reference](../server/src/sdk.json) contains Rust declarations, selected
documentation and versioned source links. The two
[Rust parity catalogs](../../compiler/tests/parity/) determine which SDK
methods appear in IntelliSense. Keep the [short explanations](../scripts/sdk-notes.mjs)
for methods without upstream descriptions in sync with the SDK implementation.
The generator flags each such entry with `editorNote`.

To regenerate the reference, start in `editor/` after installing the npm
dependencies above. Use Rust 1.96.0 with its `wasm32v1-none` target.

```sh
STELLAR_CLI_VERSION=30.1.0 CARGO_TARGET_DIR="$PWD/../target/editor-sdk" cargo +1.96.0 doc --locked --release --no-deps --target wasm32v1-none --manifest-path ../compiler/tests/parity/Cargo.toml --package soroban-sdk
node scripts/sdk.mjs ../target/editor-sdk/wasm32v1-none/doc/soroban_sdk
npm test
```

Review the generated diff with the SDK comparison tests. Check the manual
`BytesBuffer` entry against `soroban-sdk/src/bytes.rs` because rustdoc
does not publish a separate page for this type. If the SDK version changes,
update the reference link in the [editor guide](../README.md). Package again
and run the host test. Editing does not read a local Cargo registry or
request documentation over the network.
