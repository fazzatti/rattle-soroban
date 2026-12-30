# Rattle for Soroban

Edit Rattle contracts for Soroban on Stellar in `.rt` files. See syntax and
type errors as you type, complete SDK calls and fold a method’s verification
rules without hiding its implementation.

Editing works offline in desktop VS Code 1.110 and later, including
Restricted Mode. A worker runs the bundled WebAssembly language server
locally. SDK definitions come from a read-only copy of the Rust source.

Formal verification is optional. When you choose **Verify** on a saved
file in a trusted workspace, the extension runs the separately installed
[Rattle Soroban compiler](https://github.com/fazzatti/rattle-soroban#quick-start)
with the file path and, for a single method, its name. The extension
does not install the compiler, upload your source or submit transactions.

## Try it

To install a downloaded package, choose **Extensions: Install from VSIX**
in the Command Palette and select the `.vsix` file.

1. Open a new file named `hello.rt`. The language mode should say **Rattle**.
   In the default Seti file icon theme, look for a two-tone R beside the file.
2. Type `rt-contract` and select **Soroban contract** from IntelliSense.
   Press **Tab** to move between the contract name, method name and greeting.
3. Hover over `env` in `env: Env`. You should see the parameter’s type,
   its Rust declaration and a description of the contract environment.
4. On a new line in the method body, type `env.` and highlight `storage`.
   The list shows `storage()` and its return type, `Storage`. Press
   **Ctrl+Space** with the list open or click **>** to see the full
   signature and SDK documentation. Undo the edit to restore the example.
5. Place the cursor on `pub fn hello`. Both rules now have an explanation
   at the end of the line. Move to `reads {}` to see just “No storage reads
   allowed.” Hover over `reads` for the full rule. Right-click and choose
   **Rattle: Toggle Conditions Here** to hide both rules. Repeat on the
   method signature to bring them back.
6. Save the file. With a [matching compiler](#check-a-proof), click **Verify hello**
   above the method. The result lists the storage and return-value checks.

### File icons

The check mark forms the leg of the R beside `.rt` files. It adapts to
light and dark color themes. The extension adds the Stellar logo in the
upper right. VS Code uses your existing file icon theme. If the R is missing, open
**Preferences: File Icon Theme** and try **Seti (Visual Studio Code)**.
A theme can provide its own icon for `.rt` or hide language icons.
The [VS Code file icon guide](https://code.visualstudio.com/api/extension-guides/file-icon-theme#language-default-icons)
explains how themes choose which icon to show.

## Explore a contract

Open the [verified counter](https://github.com/fazzatti/rattle-soroban/blob/main/examples/verified-counter/counter.rt)
and look at `restricted_increment`.

- Hover over `requires_auth` or `modifies` to read what the rule checks.
- Use **Go to Definition** on `GUARDED` to find the storage key.
  **Find All References** includes both the rules and the implementation.
- Hover over `storage` in `let storage = env.storage().instance()` to see
  the inferred `Instance` type. Type `storage.` to explore its methods.
  Parameter hints show arguments and Rust type bounds.
- Hover over `unwrap_or` in `storage.get(&GUARDED).unwrap_or(0)` to
  see the integer type that the compiler inferred from the storage key.
- Try `current.checked_` in the method body. The suggestions show which
  arithmetic operations return `Option<u32>`. Undo the edit when finished.
- Use **Outline** to move between the contract methods, events and constants.

## Read and fold conditions

Open `examples/verified-counter/counter.rt` from this checkout. With the
default `rattle.conditionHints` setting (`active`), move the cursor between
these lines.

| Cursor location | What you see |
| --- | --- |
| `pub fn increment` | Seven explanations, one beside each rule. |
| `conditions read_count` | Both rules in the reusable group explained together. |
| `pub fn restricted_get` | “Applies 2 conditions with key = GUARDED” beside `apply`. |
| A single rule | Only that rule’s explanation, at the end of its last line. |
| The method body | The explanations disappear. |

Any line of a multiline signature selects its block. Split editors follow
their own cursors. Moving the cursor leaves your source untouched and
never starts a proof. To see all supported hints throughout the file,
choose `all` in Settings. Choose `off` for hover help alone.

A hint explains the rule even if the code breaks it. For a long formula,
the hint describes what must hold and when. Hover over the keyword for
the full explanation. While you edit an incomplete rule, only keyword
help may be available.

Put each rule on its own line so each explanation has space. A multiline
rule gets one hint beside its closing brace.

- `reads { instance[COUNT] }` allows reads of `COUNT` in instance storage.
  Reading nothing also satisfies the rule.
- `requires { x > 3 && x <= 7 }` means “x must be greater than 3 and at
  most 7.” This is the input range for the proof. Add a guard in the
  method body if other inputs must fail at runtime.

Use the folding arrow beside a method signature, or run **Rattle:
Toggle Conditions Here** from the signature or a rule. The method
body stays visible. **Rattle: Fold All Specifications** and **Rattle:
Unfold All Specifications** also work on reusable groups.

## Reuse conditions

In the counter, `get` and `restricted_get` both return a stored number
or zero if the entry is missing. They read different keys. The group
takes the key as a parameter so the two methods can share the rules.

```rust
conditions read_count(key: Symbol) {
    reads { instance[key] }
    ensures { result == old(instance[key]).unwrap_or(0) }
}
```

1. Type `rt-conditions` at file scope to start a group.
2. Type `rt-apply` between the method signature and its body. The counter
   uses `apply { read_count(COUNT) }` in `get` and
   `apply { read_count(GUARDED) }` in `restricted_get`.
3. Hover over `apply` to see the declaration and the key for that method.
   Press **F12** on `read_count` to open the group. Use **Shift+F12** on
   the declaration to find both uses.

When the rules need no arguments, omit the parameter list.

```rust
conditions NO_STORAGE {
    reads {}
    modifies {}
}
```

Write `apply { NO_STORAGE }` on each method that must avoid storage reads
and changes. The [rewards walkthrough](https://github.com/fazzatti/rattle-soroban/blob/main/compiler/soroban.md#combine-shared-rules-with-a-local-guarantee)
in `compiler/soroban.md` shows how to combine two groups with a local
rule and see which condition fails when you change the implementation.

To verify a contract that uses groups, [select compiler 0.2.0 or later](#check-a-proof).
You can edit and navigate groups without installing the compiler.

## Open the Rust source

Place the cursor on `require_auth` in `owner.require_auth()` and press
**F12**. You can also **Cmd-click** on macOS or **Ctrl-click** on Windows
and Linux with the default VS Code keybindings. The editor opens
`address.rs` at the Rust method. Use **Go Back** to return to the contract.

**Go to Definition** follows the name you select. On `owner` it takes you
to the local binding. On `Address` it opens the SDK type. For a generated
method such as `TokenClient.balance` in the [vault](https://github.com/fazzatti/rattle-soroban/blob/main/examples/vault/vault.rt),
it opens the method on the Rust interface that defines the client.

These read-only files come with the extension. A single `.rt` file is
enough. You can work offline without Cargo, a Rust project or rust-analyzer.
The Rust files show the reference SDK. The Rattle compiler lowers contract
calls directly to Soroban Wasm.

## What IntelliSense covers

The extension uses declarations in the current file and the
[Rattle Soroban dialect](https://github.com/fazzatti/rattle-soroban/blob/main/compiler/soroban.md).
It follows types through collection lookups, aliases, pattern bindings,
storage and contract calls. Incomplete expressions can limit type inference.
When a receiver is ambiguous, hover lists matching declarations or library
references. Check the owner before choosing a method. The editor does not
run local macros to discover generated names.

The bundled reference follows [Soroban Rust SDK 30.1.0](https://docs.rs/soroban-sdk/30.1.0/soroban_sdk/).
To try a generated SDK method, open the [specification example](https://github.com/fazzatti/rattle-soroban/blob/main/compiler/tests/parity/specs/contract.rt)
and hover over `TokenFnSpec::spec_xdr_balance()`. Its return type is
`[u8; 200]`. These bytes describe the interface. Reading them invokes no
token and changes no ledger entries. Press **F12** on `spec_xdr_balance`
to open the underlying `balance` declaration in the bundled Rust source.

Methods without Rust documentation have short editor explanations. Hover
links open the full reference online, including APIs outside the supported
dialect. Rust primitives, Rattle shorthand and proof clauses have inline
help. The extension leaves your project's `.rs` files to your Rust tools.

## Check a proof

Use extension 0.2.0 with the 0.4.0 compiler for the
[reusable proof library](https://github.com/fazzatti/rattle-soroban/blob/main/compiler/verification.md).
Open a saved `.rt` file in a trusted workspace. The Command Palette offers
two additional reviews.

- **Rattle: Verify and Explain Proofs** runs `verify --expand --explain`
  on the saved contract. The expansion describes what the author asked for.
  A completed result identifies the checked properties, scope and assumptions.
- **Rattle: Compare Proofs with a Receipt** lets you choose a previously
  approved `receipt.json`. Keep it alongside its entire proof directory.
  The editor passes the selected path, optimization goal and profile to the
  compiler, which reconstructs and rechecks the baseline. A missing or
  incompatible baseline requires review.

Try the [change review](https://github.com/fazzatti/rattle-soroban/tree/main/examples/proof-review)
from the terminal first, then compare `stronger.rt` with the receipt from
`echo.rt`. Changing the file makes the previous result stale. Save and run
the command again. No background proof runs as you type.

Hover over `cover`, `rejects`, `renews`, `live_until`, `invariant` and
imported laws to inspect their scope. Follow `response(price)` to its call
declaration. Under **Refactor**, review suggestions for an open read set,
a zero-amount case, the returned identity, a required renewal or a named
reply. Apply only the edits that express your intent. Every suggestion
still needs a proof.

Live checks report the first syntax or type error in the current buffer.
They do not open neighboring Wasm files. In the [file import example](https://github.com/fazzatti/rattle-soroban/blob/main/compiler/tests/parity/files/contract.rt),
the editor places an informational message on `contractimport!` when
it needs the external interface for `use rates::{Args, Client, Quote}`.
In the [implementation](https://github.com/fazzatti/rattle-soroban/blob/main/compiler/tests/parity/files/desk.rt), hovering over
`result.local` shows the imported `rates::Quote` path. Only the compiler
can check the field against the external interface.
Save the file alongside `rates.wasm` and run **Rattle: Verify Current
Contract** with compiler 0.3.0 or later. The compiler checks the dependency
and its digest before resolving the generated types. Live editing alone
does not validate the import or the rest of that contract.

A well-typed method can still violate its specification. For example,
this method promises to return the sum of two values and returns only
the first one.

```rust
pub fn total(price: u32, fee: u32) -> u32
    requires { price <= u32::MAX - fee }
    ensures { result == price + fee }
{
    price
}
```

Open the [complete example](https://github.com/fazzatti/rattle-soroban/blob/main/examples/verification-failures/wrong-total.rt)
to see why the verifier rejects it.

1. [Install compiler 0.2.0 or later](https://github.com/fazzatti/rattle-soroban#quick-start).
   Check the version with `rattle-soroban --version`.
2. Open the saved `.rt` file in a trusted workspace. Click **Verify total**
   above the function signature.
3. In **Output → Rattle Verification**, look for `✗` beside the failed
   condition. For example, `price = 0` and `fee = 1` give a result of `0`
   where the rule requires `1`.
4. Return `price + fee`, save and click **Verify total** again. Both
   conditions should have checkmarks.
5. To verify every entry point, click the checkmark in the editor title
   bar or run **Rattle: Verify Current Contract**.

The output follows your theme. Look for a green `✓` on a proved condition
and a red `✗` on a failure. A muted dot (`·`) means the counterexample
gives no verdict on that condition. The symbols remain in copied text.

### What a single-function proof covers

**Verify total** runs `rattle-soroban verify wrong-total.rt --function total`.
It runs both checks from a verified build, on the source model and on the
generated Wasm. The compiler checks the whole file for syntax and types,
then proves `total` and its local calls. It checks private helpers inside
their caller and each reachable public method’s own conditions once.
For an external call, it checks what this contract sends and assumes about
the response. The other contract’s implementation is outside the proof.

A passing `total` can share a file with an unrelated method that breaks
its own rules. A verified build will reject that file. Use **Verify Current
Contract** to check every entry point before building.

All four verification commands run locally and leave existing Wasm and
proof files alone. They never run on save or send transactions. Cancel from
the progress notification. If the file changes during a proof, save and
verify again.

The extension looks for the compiler on `PATH` and in `~/.local/bin`.
To select a specific build, set `rattle.compilerPath` to the executable’s
absolute path in your user settings.

## Troubleshooting

If a file opens as plain text, select **Rattle** in the language picker.
If **Verify** is missing, check that the workspace is trusted, the local
file ends in `.rt` and **Editor: Code Lens** is enabled. Resolve syntax or
type errors first. Private helpers have no separate action.
If verification prints usage help, check that `rattle-soroban --help` lists
`--function` and that `rattle.compilerPath` points to the same build.
If completions stop updating, run **Rattle: Restart Language Server**.
Live checks accept files up to 512 KiB. Very deeply nested expressions
can also reach the editor’s analysis limit.

Rattle Soroban is experimental. Verification covers the rules you declare
under the compiler’s [proof assumptions](https://github.com/fazzatti/rattle-soroban/blob/main/compiler/soroban.md#proof-boundaries).
Use it for development and Stellar Testnet.

This is independent software. The Stellar Development Foundation has no
affiliation with this project and does not sponsor or endorse it. The
Stellar name and [logo](https://stellar.org/brand-resources) are trademarks
of the Stellar Development Foundation. All rights reserved.
