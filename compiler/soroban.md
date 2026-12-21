# Typed Soroban contracts

Use this guide to write a `.rt` contract for **Stellar protocol 30**.
Start with the [examples](../examples/) or check the
[Stellar compatibility guide](compatibility.md) before porting Rust code.

## Read a contract

This is the read path of the [membership example](../examples/membership/membership.rt).
It returns `false` for a missing membership and at the expiry ledger.

```rust
#![dialect(Rust)]
#![soroban]

use soroban_sdk::{contract, contractimpl, contracttype, Address, Env};

#[contracttype]
enum DataKey {
    Expires(Address),
}

#[contract]
pub struct Membership;

#[contractimpl]
impl Membership {
    pub fn active(env: Env, member: Address) -> bool
        reads { persistent[DataKey::Expires(member)] }
        ensures { result == (env.ledger().sequence() < persistent[DataKey::Expires(member)].unwrap_or(0)) }
    {
        let storage = env.storage().persistent();
        env.ledger().sequence() < storage.get(&DataKey::Expires(member)).unwrap_or(0)
    }
}
```

A caller supplies `member`. Soroban supplies `env`. The body looks up one
entry and compares the deadline with the current ledger. The two lines before
the body are verification rules. `reads` limits access to this member’s key.
`ensures` specifies the answer. Omitting `modifies` forbids writes.

To verify the complete contract, run `make -C examples/membership build`
from the repository root. Expect the constructor and three methods to pass.

### Which parts are Rattle?

| Part | Role |
| --- | --- |
| [Anthropic Rattle](https://github.com/anthropics/rattle) | The supported subset includes functions, integer expressions, control flow and logical claims such as `requires` and `ensures`. |
| Soroban surface | `#![soroban]` selects the typed compiler. It recognizes the contract declarations, value types, `Env` calls and a fixed set of SDK macros. A single `#![no_std]` header also selects this dialect. |
| Verification extensions | Key-specific `reads` and `modifies`, event and authorization rules, `traps_if`, `#[view]` and `#[bounded]` describe Soroban behavior. [`conditions` and `apply`](#reuse-conditions) let methods share rules. These are Rattle Soroban extensions. |

The compiler emits Wasm directly and generates a [Rattle model](#proof-boundaries)
for the upstream prover. The SDK comparison uses Rust only in the
[test workspace](tests/README.md#stellar-sdk-host). A contract build never
invokes `rustc` on the contract.

## Types and values

The [Stellar type guide](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/built-in-types)
describes the values on the wire. The [type fixture](tests/fixtures/builtins.rt)
covers the full set of interface tags. The compiler emits standard
`contractspecv0` XDR.

| Group | Source types | Example or limit |
| --- | --- | --- |
| Scalars | `()`, `bool`, `u32`, `i32`, `u64`, `i64`, `u128`, `i128` | Use `i128` for token amounts. Use suffixes such as `0i128` for literals whose type matters. |
| Wide integers | `U256`, `I256` | `I256::from_i128(&env, amount)` widens an amount. `to_i128()` returns an option. |
| Ledger time | `Timepoint`, `Duration` | Use `Timepoint::from_unix(&env, t)` and `Duration::from_seconds(&env, n)`. Read with `to_unix()` and `to_seconds()`. |
| Accounts | `Address`, `MuxedAddress` | A muxed destination has a base `address()` and an optional `id()`. |
| Data | `Symbol`, `String`, `Bytes`, `BytesN<N>` | Use `symbol_short!("paid")` for up to nine characters and `Symbol::new(&env, "LongerName")` for up to 32 ASCII letters, digits or underscores. Create text with `String::from_str(&env, "hello")`. |
| Collections | `Vec<T>`, `Map<K,V>`, tuples | Use `vec![&env, 1u32, 2]`, `map![&env, (key, value)]` and `(a, b)`. Tuples hold up to 12 fields. |
| Optional and fallible | `Option<T>`, `Result<T,E>` | `None` uses the void sentinel. Nested options and optional void are rejected. Use `Error` or a declared contract error for `E`. |
| Host values | `Val`, `Error` | Erase a type with `value.into_val(&env)`. Inspect a `Val` with `is_void()`, `is_true()` or `is_false()`. Use a type annotation and `as_type()` for a runtime check. |
| User-defined values | `#[contracttype]`, `#[contracterror]` | Named and tuple structs, integer enums, tagged unions and contract error codes. Use `#[repr(u32)]` for numbered variants. |

### Names, metadata and the contract interface

Imports and type aliases resolve within the supported dialect.
A concrete alias such as `type Count = u32;` exports the underlying
interface type. It does not change the storage key or value encoding.
An error enum may be named `Error`. Use `soroban_sdk::Error` for the host
type when both names occur together.

Use `contractmeta!(key = "description", val = "Ledger credits");` to add a
literal key and value to `contractmetav0`. The [journal](tests/parity/journal/contract.rt)
also shows how the compiler selects types and events for `contractspecv0`.
Unused declarations can disappear from the published interface. This
affects generated bindings, even when the executable and stored data are
unchanged. Check the generated `interface` when upgrading an existing contract.

### Updating a local record

Use `let mut` to replace a field of a record, tuple or tuple struct. For
example, `next.0.amount += delta` changes the amount in the first item
of a tuple. A copy made before this assignment keeps its original value.
Persist an edit with `set` or `update`. Assigning to a local field alone
does not write to storage.

For a primitive compound assignment, Rust evaluates the right-hand side
before reading the destination. The [nested update tests](tests/parity/tests/records.rs)
include a reset on the right that prevents overflow at `u32::MAX`. The
source proof tracks the condition through the updated record.

### Reading an older record

A named `#[contracttype]` struct decodes by field name. SDK 30 and the
compiler read a missing optional field as `None`. Unknown symbol fields
are ignored. Encoding the value again writes the declared fields, including
an explicit void for an absent option. A missing required amount fails
conversion. A map key of the wrong type can abort even a fallible read.

A `Vec<Receipt>` or `Map<K, Receipt>` loads its entries lazily. Forwarding
the collection can preserve additional fields that disappear after decoding
and rewriting an individual record. Check [old and new records](tests/parity/tests/records.rs)
before adding a field to a deployed contract.

Tuples and tuple structs decode by position. The host unpacks all fields
before the compiler checks any individual type. Passing `(1u32,)` to
a function expecting `(Receipt, u32)` fails with `Object/UnexpectedSize`
in transaction simulation. [Tuple tests](tests/parity/tests/records.rs)
check missing and extra fields against the SDK.

### Integer behavior

In an SDK-style `#[contractimpl]`, an unconstrained integer literal
defaults to `i32`. Context such as a method’s return type, a binding’s type
or a typed arithmetic operand can select a different integer type.
The compiler supports local inference. Give a binding an explicit type if
Rust would have to infer it from later statements.

**Check existing storage before upgrading.** These writes have different
[ledger encodings](tests/parity/literals/contract.rt), even for zero.

| SDK expression | Stored value |
| --- | --- |
| `s.set(&KEY, &0)` | `i32` |
| `s.set(&KEY, &0u32)` | `u32` |
| `s.set::<_, i128>(&KEY, &0)` | `i128` |

Older experimental builds chose `u32` for an unconstrained positive
literal. If the ledger already holds that type, use an explicit suffix
for writes and `s.get::<_, u32>(&KEY)` for reads. Another call on the
same key cannot determine the type of a bare numeric fallback. An
inconsistent schema fails compilation. The original standalone Rattle
function syntax retains its unsigned default.

Ordinary arithmetic checks overflow and division by zero. Division truncates
toward zero. **Use the right remainder for the type.** With primitive signed
integers, `-7_i64 % 3` returns `-1`. For the nonnegative value `2`, use
`rem_euclid`. Soroban's wide `I256` API uses Euclidean remainder.

A zero divisor also matters when handling a failed call. Dividing a
[primitive integer](tests/parity/tests/amounts.rs) by zero traps in Wasm.
Calling `div` on [SDK `I256` or `U256` values](tests/parity/tests/wide.rs)
raises an arithmetic error in the host. Use `checked_div` and handle `None` to
return your own contract error.

| Operation | Behavior |
| --- | --- |
| `checked_add`, `checked_sub`, `checked_mul`, `checked_div` and `checked_rem` | Return an option. In particular, signed `MIN % -1` traps while `checked_rem` gives `None`. |
| `as` between supported primitive integers | Narrowing discards high bits. Widening a negative signed value extends its sign. This can change an amount silently. |
| `checked_shl` and `checked_shr` | Check the shift count against the bit width, including when result bits are discarded. |
| `wrapping_*` and `overflowing_*` | Supported for primitive add, subtract, multiply, shifts and powers. The latter returns a value and an overflow flag. |
| `saturating_*` | Clamp primitive additions, subtractions, multiplications and powers at the nearest limit. |
| `pow` and `checked_pow` | Use a `u32` exponent. A checked primitive power returns `None` on overflow. |

`n as u8` takes the low byte for byte operations. Use a checked conversion
such as `I256::to_i128` when losing high bits would be an error. See the
[boundary cases](compatibility.md#integer-porting-checks), [paired methods](tests/parity/limits/contract.rt)
and [vault rounding rules](../examples/vault/vault.rt).

### Collections and bytes

Bind an editable collection with `let mut`. `items.push_back(value)` and
`balances.set(owner, amount)` update the local value, leaving earlier
clones unchanged. The last value wins for a repeated key in a map literal.

- Use `get` for an optional lookup or `get_unchecked` to trap on absence.
  `try_get` and the [fallible iteration methods](tests/parity/fallible/contract.rt)
  let you distinguish a missing entry from a conversion failure.
- Use `items.remove(index);` to tolerate a missing item or
  `items.remove(index).is_some()` to test removal directly. Use
  `remove_unchecked` if the item must exist. A unit option cannot cross
  a contract boundary. Bind the boolean instead of `Option<()>`.
- `bytes!` and `bytesn!` preserve leading zero bytes in literals.
  [Buffer operations](tests/parity/buffer/contract.rt) include slicing and
  copying. [Fixed-width values](tests/parity/fixed/contract.rt) carry their
  byte length in the type. [Vectors](tests/parity/vectors/contract.rt) and
  [maps](tests/parity/maps/contract.rt) demonstrate iteration and editing.

Soroban encodes `None` as void and `Err` as an error value. Wrapping a
dynamic void in `Some` or an error in `Ok` traps. If a `Vec<Val>` or
`Map<K, Val>` can contain void, check the length or key before indexing.
An optional lookup of a present void entry traps to keep it distinct from
an absent entry.

## Functions and storage

Put `#[contract]` on one unit struct and `#[contractimpl]` on an `impl`
block for that struct. Public methods become entry points. You can split
methods across blocks. Use `__constructor` for deployment and `__check_auth`
for contract accounts. A method that needs the host takes `Env` or `&Env` as
its first parameter. Soroban allows up to **32 arguments** per exported
function. The environment stays out of the public interface and does not
count toward that limit. For a long argument list, group related values in
a [contract record](#types-and-values). This changes the public signature,
so update existing callers as well.

Use `_: Env` for an unused environment. As in the SDK, leading
underscores on input names disappear from the public specification.
For example, `_amount` becomes `amount` in a generated client. Refer to
`_amount` in the implementation and its rules.

Call private helpers with `Self::helper(&env, value)`. A helper may
take immutable references such as `&Address`. Public methods accept
values, apart from the optional environment reference. A helper marked
`#[view]` may compute values and read storage inside a rule. It cannot write,
emit an event, call another contract or draw random values. Bind SDK
handles to immutable locals, for example `let storage = env.storage().persistent()`.

### Storage keys

Choose a domain and define the key’s wire representation before storing data.
Renaming a Rust constant preserves stored data when its symbol stays the same.
Changing a symbol into a unit enum variant changes the ledger key.

| Source key | Stored key | When to use it |
| --- | --- | --- |
| `const COUNT: Symbol = symbol_short!("count");` | A bare symbol `count` | Preserve an existing singleton, as in the [counter](../examples/verified-counter/counter.rt). |
| `DataKey::Count` | A vector containing the symbol `Count` | Use an enum variant for a new singleton. |
| `DataKey::Balance(who)` | The tag and the address | Store a separate entry for each holder. |
| `DataKey::Pair(who, index)` | The tag, address and index | Use two payload fields. |
| `DataKey::Pair((who, index))` | The tag and a nested address/index tuple | Preserve an existing compound table key. The [vault](../examples/vault/vault.rt) uses this shape for allowances. |

Use a constant symbol, a known enum variant or a supported scalar key
such as `Address` or `u32`. `BytesN<N>` and `Bytes` with identical content
refer to the same key. An immutable local can hold a key.

A dynamic `Symbol` may identify the same entry as a constant. The compiler
checks them as one key space, so the stored types must agree. A raw `Val`
key can contain any other key. Use it only as the sole key type in that
domain. See the [alias tests](tests/parity/state/contract.rt). A given
key shape in one domain must have one stored type.
The compiler infers it from declarations, writes and surrounding expressions.
If inference is ambiguous, use `storage.get::<_, Address>(&ADMIN)`.

| Domain | Use | Lifetime |
| --- | --- | --- |
| `env.storage().instance()` | Small shared settings such as an administrator | Tied to the contract instance |
| `env.storage().persistent()` | Durable records such as balances | Each key has an independent lifetime and can be restored |
| `env.storage().temporary()` | Short-lived records such as a nonce | Expired entries cannot be restored |

### Read, update and expire entries

- `storage.get(&key)` returns `Option<T>`. Use `has` to test presence, `unwrap_or` to supply a default or `unwrap` to require an existing entry.
- `storage.set(&key, &value)` stores a value. `storage.remove(&key)` requests a deletion even when the entry is absent. Include the key in `modifies` and account for write access during simulation.
- `storage.update(&key, |v: Option<u32>| v.unwrap_or(0) + 1)` reads the key once, stores the callback’s result and returns it.
- `try_update` accepts a callback returning `Result<T, E>`. An `Err` skips the final write. If the caller handles the error, other writes made inside the callback remain. Finish the inline closure with its value. Explicit `return` and `?` inside it are unsupported.
- `storage.extend_ttl(&key, threshold, extend_to)` extends a persistent or temporary entry. On instance storage, omit the key. Instance and persistent storage also support `extend_ttl_with_limits`. `env.storage().max_ttl()` returns the maximum remaining lifetime in ledgers.

The [storage fixture](tests/fixtures/sdk_storage.rt) and its
[host tests](tests/host/tests/sdk/) exercise the different key encodings,
update callbacks and TTL operations. Ledger TTL and an application's own
expiry checks are independent.

### Alternative declarations

Older typed sources can still declare exports with `#[contract] pub fn` and
storage with `#[instance] static Admin: Address;` or
`#[persistent] static Shares: Table<Address, i128>;`. In that form
`Admin.get()` requires an entry, `Shares.get_or(owner, 0)` supplies a
fallback and collection changes return new values. Keep free-function
exports and struct exports separate. A contract cannot combine static
storage slots with SDK storage operations. Use `env.executable_refs()` for
[shared executable references](#shared-executable-references).

### Handling missing values and errors

Declare stable codes with `#[contracterror]`. Use
`assert_with_error!(&env, condition, ErrorType::Case)` for a runtime guard
or `panic_with_error!(&env, ErrorType::Case)` to fail immediately.

Use `?` to return early from a function. An `Option` returns `None` when the value is absent. A `Result` returns the original error. Both functions must use the same error type, but their success types can differ.

For example, `let total = amount.checked_mul(3).ok_or(QuoteError::TooLarge)?;` multiplies a quote by three. If the multiplication overflows, `ok_or` turns the missing value into a specific error and `?` returns it to the caller.

Use `if let` to bind a present value in just one branch. The compiler
evaluates the expression once. The [score contract](tests/parity/state/contract.rt)
reads a persistent entry and returns the caller's fallback if the key is missing.

```rust
if let Some(score) = e.storage().persistent().get::<_, u32>(&KEY) {
    score
} else {
    fallback
}
```

Use `let Some(value) = entry else { return Err(Error::Missing); };`
to handle a missing value before continuing. End the fallback block
with an explicit `return`. It cannot use the new binding.

`unwrap_optimized()` traps on a missing value or an error. To supply a
fallback, use `unwrap_or_default()` for supported scalars, options and
records with `#[derive(Default)]`. A record can derive defaults for
primitive integers, booleans, unit, `Val` and optional fields. A required
`Address` has no default.

Use `match` or `matches!` to check a case. A nested arm such as
`Ok(Ok(value))` examines the payload only after both successful
discriminants match. Patterns support named cases, literals and single
nested payloads. Include the missing cases or a final `_`. Match guards
and general Rust destructuring are outside the subset.

Where you handle the error determines which writes survive.

- Inside the contract, a caller can `match` a helper's `Err` and continue. Returning from a helper does not undo its writes.
- At the contract boundary, returning an error rolls back the invocation. An `Ok` returns the underlying value. An `Option` returning `None` still counts as a successful invocation.
- Across contracts, a normal client call propagates failure. Use a `try_` method to inspect the failure or provide a fallback. A failed callee's writes stay rolled back even if the caller continues.

See the [quote service](tests/fixtures/fallible.rt), its [client](tests/fixtures/fallible_client.rt) and the [rollback tests](tests/host/tests/fallible.rs). In a specification, use `is_ok`, `is_err`, `is_some` or `is_none` to establish which case holds before calling `unwrap` or `unwrap_err`.

### Diagnostics in a release build

`assert!`, `assert_eq!` and `assert_ne!` are active checks. `panic!()` or
`panic!("message")` aborts. Use literal messages. General Rust panic
formatting is unavailable. Use a contract error when callers must
distinguish failure codes.

`log!` and `debug_assert!`, including its equality and inequality variants,
type-check their arguments but do not evaluate them in a release build.
In contrast, a direct `env.logs().add("value", &[value])` evaluates its
arguments before omitting the log. Keep side effects and safety checks
out of debug macros. The [diagnostics pair](tests/parity/diagnostics/contract.rt)
and its [execution tests](tests/parity/tests/diagnostics.rs) show exactly
which writes survive.

## Specifications

In [VS Code](../editor/#read-and-fold-conditions), place the cursor on a
clause for an inline explanation. Hover over its keyword for details.
**Rattle: Toggle Conditions Here** collapses just this section.
Run **Rattle: Verify Current Contract** for proofs.

Give every export at least one rule for a verified build. Rules describe
what the method must do. For instance, `requires_auth { owner }` requires
an actual `owner.require_auth()` call in the body.

In a rule, `instance[COUNT]`, `temporary[key]` and
`persistent[DataKey::Balance(who)]` denote **optional** values. Use
`old(instance[COUNT]).unwrap_or(0)` to treat a missing initial count as
zero. Keep the option when a missing entry must differ from a stored zero.

| Rule | Meaning |
| --- | --- |
| `requires { amount > 0 }` | Local guards and checked operations must succeed throughout the stated domain. The rule adds no executable check. |
| `ensures { instance[COUNT] == Some(result) }` | The final state must hold this value on successful calls satisfying the preconditions. |
| `traps_if { amount < 0 }` | No successful path is allowed when the condition holds. The rule does not specify an error code. |
| `reads { instance[ADMIN] }` | Only the listed keys may be read. Omission allows reads. An empty list forbids them. |
| `modifies { persistent[DataKey::Balance(who)] }` | Permit writes, removals and lifetime changes only on the listed keys. Omission forbids changes. |
| `modifies { env.storage().persistent().extend_ttl(&key, 100, 200) }` | Permit just this lifetime extension. A write or removal on the same key fails verification. |
| `requires_auth { owner }` | Request authorization from this address before writes, events or external calls. To bind arguments, use `owner.require_auth_for_args(args)` in both the rule and the body. |
| `calls { token::balance(asset, owner) }` | Require this target, method and argument list. `response(0)` names the result of the first declared call. |
| `emits { Paid(owner, amount) }` | Require this declared event and its field values, in declaration order. |
| `validates { env.crypto().ed25519_verify(&key, &payload, &sig) }` | Require a signature check with these arguments. |
| `authorizes { env.authorize_as_current_contract(entries) }` | Require this nested authorization request. |
| `uses { env.storage().instance().extend_ttl(15000, 25000) }` | Permit this host operation with these arguments. A bare host name allows any arguments for that operation. |

A getter can refresh the lifetime of a live record while leaving its value
alone. Write the exact `extend_ttl` or `extend_ttl_with_limits` call in
`modifies` to limit the permission to that key, storage class and set of
arguments. This permits a conditional refresh. It does not require the
refresh to run or prove when the host will archive an entry. For instance
and code lifetimes, use `uses`. See [the storage pair](tests/parity/state/contract.rt)
and the [vault balance query](../examples/vault/vault.rt).

For a custom argument list, convert a tuple with
`owner.require_auth_for_args((first, second).into_val(&env))`. A named
tuple works as well. The [authorization tests](tests/parity/tests/access.rs)
exercise a matching signature and one with the amounts reversed.
A `BytesN<N>` value can use `.into()` when the destination expects
`Bytes`, as in a signature payload.

The verifier checks order and count **within** each of `requires_auth`,
`calls`, `emits`, `validates` and `authorizes`. Omitting one of these clauses permits
no effects of that kind. Use guarded entries for conditional effects, such
as `emits { if enabled { Paid(owner, amount) } }`. An authorization or
signature check must precede writes, events and external calls.

Without `requires` the verifier checks successful executions and demands
at least one feasible success. A successful proof need not mean the method
succeeds for every input.

**Optional shorthand.** The [vault](../examples/vault/vault.rt) and
[RWA](../examples/rwa/rwa.rt) use unambiguous wire names in longer rules.
For instance, `Shares[owner]` refers to the value of
`persistent[DataKey::Shares(owner)]`. In this shorthand missing numbers
default to zero and booleans to false. Use `Shares.has(owner)` to check
presence. A bare table name in a frame permits every key in that table.
Use the explicit domain when multiple keys share a name.

### Reuse conditions

Write a rule directly on a method when it explains just that operation.
When several methods make the same promise, name their shared rules with
`conditions` at file scope. Use `apply` between a signature and its body.
Both keywords are Rattle Soroban extensions.

#### Pass a storage key

The [counter](../examples/verified-counter/counter.rt) has two getters.
Each can read one key and must return its previous value, or zero if that
key was absent. Only the key changes.

```rust
conditions read_count(key: Symbol) {
    reads { instance[key] }
    ensures { result == old(instance[key]).unwrap_or(0) }
}
```

| Method | Rule in the method | What `key` refers to |
| --- | --- | --- |
| `get` | `apply { read_count(COUNT) }` | The public counter |
| `restricted_get` | `apply { read_count(GUARDED) }` | The owner-controlled counter |

The verifier checks each method separately. In `get`, writing the two
clauses below has the same effect as applying `read_count(COUNT)`.

```rust
reads { instance[COUNT] }
ensures { result == old(instance[COUNT]).unwrap_or(0) }
```

The body still has to call the storage API. `reads` limits which entries
the method may read. It does not require a read. The `ensures` clause is
what rules out a getter that always returns zero. Follow the
[counter walkthrough](../examples/verified-counter/README.md#reuse-conditions)
to try both bindings.

#### Combine shared rules with a local guarantee

Save this example as `rewards.rt`. Both methods award points without
touching storage. They share the rule that the total must increase.
Each method sets its own input limit and says exactly how many points
to return.

```rust
#![dialect(Rust)]
#![soroban]

use soroban_sdk::{contract, contractimpl};

const MAX_POINTS: u32 = 1000;

conditions NO_STORAGE {
    reads {}
    modifies {}
}

conditions bounded(points: u32, limit: u32) {
    requires { points > 0 && points <= limit }
    ensures { result > points }
}

#[contract]
pub struct Rewards;

#[contractimpl]
impl Rewards {
    pub fn double(balance: u32) -> u32
        apply { NO_STORAGE }
        apply { bounded(balance, MAX_POINTS) }
        ensures { result == balance * 2 }
    {
        balance * 2
    }

    pub fn bonus(amount: u32) -> u32
        apply { NO_STORAGE }
        apply { bounded(amount, 100) }
        ensures { result == amount + 10 }
    {
        amount + 10
    }
}
```

Run `stellar rattle verify rewards.rt` or `rattle-soroban verify rewards.rt`
with [compiler 0.2.0 or later](../README.md#quick-start).
Expect five conditions per method.

| Form | How to read it |
| --- | --- |
| `apply { NO_STORAGE }` | Apply the two permissions without arguments. Empty `reads` and `modifies` forbid storage reads and changes. |
| `apply { bounded(balance, MAX_POINTS) }` | Bind the group parameters to a method input and a constant. The proof covers balances from 1 through 1,000. |
| `apply { bounded(amount, 100) }` | Pass a literal limit. The proof covers amounts from 1 through 100. |
| `ensures { result == amount + 10 }` | Require a specific bonus in addition to the shared promise that the total increases. |

**Try a failing proof.** Change only the body of `bonus` to `amount + 5`.
Keep the `ensures` line unchanged. Run the following command.

```sh
stellar rattle verify rewards.rt --function bonus
```

Look for this part of the report if you copied the example as shown.

```text
    bounded(amount, 100) applied on line 33
    · L14   requires { points > 0 && points <= limit }
    · L15   ensures { result > points }
    ✗ L34   ensures { result == amount + 10 }
```

For an amount of 1, the method now returns 6. It still increases the total,
but the local rule requires 11. The cross identifies the broken promise.
A dot means this counterexample gives no verdict on that rule. Restore
`amount + 10` and run the same command to see all five checks pass.

**A precondition sets the proof domain.** In the original example,
`bonus(101)` returns `111` even though the proof covers only 1 through 100.
If other inputs must fail, add a guard to the body and a corresponding
`traps_if` clause. The [counter increment](../examples/verified-counter/README.md#check-just-the-increment)
shows how to describe the success and overflow cases separately.

#### Binding and ordering

- Give every parameter a type. Pass arguments by position. Method inputs,
  constants and literals are supported. Expressions such as
  `bounded(amount + 1, 100)` are rejected.
- `result`, `old(…)` and `response(i)` refer to the applying method. Use
  `env` for its environment when available. A group sees module constants
  and storage declarations. Pass method inputs explicitly.
- Each use checks the group's expressions in its own context. Groups and
  inline rules keep their source order, including external call numbering.
  Declare `reads`, `modifies` and `uses` at most once each per phase.
  An extra declaration cannot widen an earlier permission.
- Groups must be nonempty and defined in the same file. Apply one group
  per clause. A group cannot apply another group. Keep rules for a
  [terminal vector loop](#verifying-a-vector-loop) inline.

Groups add no exports, storage keys, runtime checks or Wasm instructions.
A failed grouped condition identifies the rule and the application site.
Even `--unverified` checks names, argument types and rule syntax.

### Events and batches

Declare an event with `#[contractevent]` and mark indexed fields with
`#[topic]`. Publish it with `Paid { owner, amount }.publish(&env)`.
Struct contracts default to a snake-case topic and a map payload.
Specify `topics` and `data_format` explicitly to preserve an existing
event's wire format. The [counter](../examples/verified-counter/counter.rt)
keeps its capitalized `Increment` topic and a single numeric value.
The [vault](../examples/vault/vault.rt) shows multiple topics and a
routing ID. Older free-function sources also support `Paid::emit(owner, amount)`.

### Verifying a vector loop

For a method that processes a vector in order, write the usual Rust range
loop. Put the same range in each rule that describes a single item. This
complete example counts visits, including repeated addresses.

```rust
#![dialect(Rust)]
#![soroban]

use soroban_sdk::{contract, contractimpl, contracttype, Address, Env, Vec};

#[contracttype]
enum Key {
    Visits(Address),
}

#[contract]
pub struct Attendance;

#[contractimpl]
impl Attendance {
    pub fn record(env: Env, signer: Address, attendees: Vec<Address>)
        requires_auth { signer }
        modifies { for i in 0..attendees.len() { Visits[attendees[i]] } }
        ensures { for i in 0..attendees.len() {
            Visits[attendees[i]] == old(Visits[attendees[i]]) + 1
        } }
    {
        signer.require_auth();
        for i in 0..attendees.len() {
            let key = Key::Visits(attendees.get_unchecked(i));
            let storage = env.storage().persistent();
            let visits: u32 = storage.get(&key).unwrap_or(0);
            storage.set(&key, &(visits + 1));
        }
    }
}
```

Save this as `attendance.rt`. Run
`rattle-soroban build attendance.rt --smt-dir proof -o attendance.wasm`.
The build reports one result for `record`. Inspect `proof/record.smt2`
for the entry check and `proof/record.item.smt2` for the step.

- **Entry.** The signer must authorize the call even when the list is empty.
  The rule accepts any signer. An organizer-only policy would also need to
  check the signer's identity.
- **One step.** For any valid `i`, the only allowed write is to the current
  attendee's key. Here `old` means the value at the start of that step.
  If Alice appears twice and starts at 3, the two steps take her to 4 and
  then 5. A trap anywhere rolls back the entire call.
- **Loop structure.** The [proof pass](src/soroban/proof/iteration.rs)
  checks that the loop starts at zero, advances by one, and tests the length
  of the same unchanged vector argument. This removes the need for a fixed
  batch limit. Execution still consumes the host's resource budget.

Use this form for the last statement of a public method returning `()`.
Use a fresh index and a vector parameter. Put authorization, pre-loop
calls and guards before the loop. Give the entry and the item at least
one rule each. Use `reads {}` for an entry that does no work. Item rules
can describe `reads`, `modifies`, `emits`, `calls`, `uses`, `traps_if`
and `ensures`. Number `response(i)` separately for each phase.

The step starts from arbitrary storage. It cannot depend on locals created
before the loop, change the inputs, return early or contain another loop
without a fixed bound. This form proves the transition for each successful
step. To check a final aggregate or carry an accumulator, use a bounded
loop. The [RWA token](../examples/rwa/rwa.rt) shows ordered batch minting,
transfers, burns and freezes.

### Bounded loops

For a fixed maximum, write `#[bounded(4)] for i in 0..items.len()` or
`#[bounded(10)] while condition`. The code traps if more iterations are
needed, even with `--unverified`. The maximum declared bound is 64.
Large expansions can exceed the compiler's instruction limit. Use the
same bound in per-element claims and effects.

Use `#[bounded(4)] for value in items.iter()` to visit values directly.
For maps, use `for (key, value) in entries.iter()` with a bound. The
compiler evaluates the collection once and uses the host's key order.
The [iteration fixture](tests/fixtures/iteration.rt) shows vectors, maps
and bytes.

## Contract clients

Read a local contract's interface without submitting a transaction. With the compiler on `PATH`, run these commands at the repository root.

```sh
make -C examples/vault build
rattle-soroban client examples/vault/out/vault.wasm --name Vault
```

The command prints a file header, referenced types and a
`#[contractclient(name = "Vault")]` trait. Reserved host callbacks are omitted.
Here is a complete caller using just one method.

```rust
#![dialect(Rust)]
#![soroban]

use soroban_sdk::{contract, contractclient, contractimpl, Address, Env};

#[contractclient(name = "Vault")]
trait VaultApi {
    fn preview_deposit(assets: i128) -> i128;
}

#[contract]
pub struct Quote;

#[contractimpl]
impl Quote {
    pub fn preview(env: Env, vault: Address, assets: i128) -> i128
        calls { Vault::preview_deposit(vault, assets) }
        ensures { result == response(0) }
    {
        let client = Vault::new(&env, &vault);
        client.preview_deposit(&assets)
    }
}
```

The client captures the target address once. In a `calls` rule, write that
address as the first argument. `response(0)` makes the result of the call
available to subsequent rules. The example proves that `preview` returns
the value supplied by the chosen vault. The vault defines the exchange rate.

Number calls in declaration order, starting at zero. If a call is conditional,
use its response only where the call runs. For example, this rule skips a
balance lookup for a zero amount. Returning zero without consulting the asset
contract satisfies that branch.

```rust
calls { if amount > 0 { token::balance(asset, owner) } }
ensures { result == (if amount > 0 { response(0) } else { 0 }) }
```

A later call still uses `response(1)` when the first is skipped. A `calls`
or `emits` condition can depend on an earlier response or on `result`. The
verifier checks whether the call actually ran on each path that reads its
response. Reading an absent response fails verification, even if the
expression would otherwise be true.

Use `token::TokenClient::new(&env, &asset)` for token methods and
`token::StellarAssetClient::new(&env, &asset)` for issuer operations.
The deprecated `token::Client` spelling still selects the ordinary token
client. Move any issuer calls on that alias to `StellarAssetClient`.
The [treasury pair](tests/parity/tokens/contract.rt) shows transfers,
allowances, trustlines, issuance and recovery against a Stellar Asset Contract.

### Prepare token arguments

Use `token::TokenArgs` for the token interface and `token::StellarAssetArgs`
when you also need issuer operations. A builder returns the SDK argument
tuple. It does not call the asset or check a balance. For example, the
following code signs a delegated transfer in the order expected by
`transfer_from`.

```rust
let args = TokenArgs::transfer_from(&spender, &from, &to, &amount);
spender.require_auth_for_args(args.into_val(&e));
```

Import `soroban_sdk::{token::TokenArgs, IntoVal}`. To include the asset
address or a deadline in the signed payload, construct a tuple with those
fields explicitly. The builder includes only the method arguments.
Converting a zero-argument tuple such as `TokenArgs::name()` to `Vec<Val>`
produces an empty vector. See the [complete contract](tests/parity/payloads/contract.rt)
and [signature tests](tests/parity/tests/payloads.rs).

### Nested call results

Given a client declaration that returns `Result<T, E>`, a normal call
such as `client.attempt(&yes)` delivers `T`. A remote failure propagates.
A generated `client.try_attempt(&yes)` or an explicit
`env.try_invoke_contract::<T, E>(&target, &method, args)` separates
the remote call from decoding its return value. Use `soroban_sdk::Error`
for a general error or your own `#[contracterror]` enum for `E`.

| Match arm | What happened | Callee writes |
| --- | --- | --- |
| `Ok(Ok(value))` | Call and conversion succeeded | Retained |
| `Ok(Err(_))` | The call succeeded but the response could not be decoded as `T` | Retained |
| `Err(Ok(error))` | The remote error converted to `E` | Rolled back |
| `Err(Err(InvokeError::Contract(code)))` | A contract code was outside the named error enum | Rolled back |
| `Err(Err(InvokeError::Abort))` | The failure could not be decoded as the named contract error | Rolled back |

The table assumes the caller handles the result and finishes successfully.
A later failure in the caller can still roll back the whole invocation.
Unrecoverable failures such as budget exhaustion can abort the transaction.
Handle these nested results locally. Use `Err(_)` for conversion failures.
See [generated clients](tests/parity/clients/contract.rt) and the
[storage rollback tests](tests/parity/tests/clients.rs).

For a dynamic normal call use `env.invoke_contract::<T>(&target, &method, args)`.
The method is a `Symbol` and the arguments are a `Vec<Val>`. The
[relay contract](tests/parity/cross/contract.rt) shows both forms.

### Rattle shorthand

The static shorthand `Quotes::try_reserve(target, amount)` and the untyped
`env.try_invoke_contract(&target, &method, args)` expose a single wire
result with an `Error` channel. They keep the earlier Rattle semantics.
When porting SDK code, prefer a bound client or explicit result types.
A `calls` rule records the actual wire call. Use the same client expression
in the rule when the standard and shorthand result types differ.

## Implement an existing interface

After building the vault, run this command from the repository root.

```sh
rattle-soroban interface examples/vault/out/vault.wasm --name Shares
```

It prints public signatures, including host callbacks, and declarations for
user types and events. Keep the declarations in your new `.rt` file and add
your own functions and rules.

An interface must [preserve exported type names](tests/interfaces.rs).
A published contract error enum named `Error` keeps that name. The built-in
host error appears as `soroban_sdk::Error` when a distinction is needed.
Generated clients can use a local name to avoid a collision. See the
[Stellar counter](compatibility.md#can-i-compile-stellars-counter).

This complete example implements a fee quote.

```rust
#![dialect(Rust)]
#![soroban]

use soroban_sdk::{assert_with_error, contract, contracterror, contractimpl, Env};

#[contractinterface]
trait FeeQuote {
    fn quote(amount: i128) -> i128;
}

#[contracterror]
enum FeeError {
    Negative = 1,
}

#[contract]
pub struct Fees;

#[contractimpl]
impl Fees {
    pub fn quote(env: Env, amount: i128) -> i128
        traps_if { amount < 0 }
        ensures { result == amount / 100 }
    {
        assert_with_error!(&env, amount >= 0, FeeError::Negative);
        amount / 100
    }
}
```

The compiler checks public method names, parameter names, parameter types and return types, even with `--unverified`. Additional methods are allowed. The interface adds no runtime code. Use `emits` to require an event and `ensures` for behavior. Declaring an interface alone cannot prove either. Use `client` to call a deployed implementation.

## Host functions

`env.ledger().sequence()`, `env.ledger().timestamp()`,
`env.current_contract_address()`, `env.crypto().sha256(&data).to_bytes()`
and `value.to_xdr(&env)` expose common host operations. See the
[receipt example](tests/fixtures/settlement.rt) for a receipt bound to a
muxed destination, asset and amount. The low-level forms are also available
for [factory deployment](tests/fixtures/control.rt),
[nested authorization](tests/fixtures/delegation.rt) and
[account policies](tests/fixtures/wallet.rt).

The [ledger and host fixture](tests/fixtures/lifecycle.rt) shows TTL extension, XDR, signature checks, random byte buffers, shuffling and an inclusive random range. The verifier checks bounds and lengths for these random outputs. It makes no statistical claims about randomness.

### SDK services and value wrappers

Use `env.crypto().sha256(&data)` or `keccak256` to create a digest.
Keep that result in an immutable local for the signature methods that
require a hash. Raw `BytesN<32>` supplied by a caller cannot stand in for
a trusted digest. The account callback may receive the host's `Hash<32>`.
See the [signature pair](tests/parity/signatures/contract.rt).

The `bls12_381` and `bn254` services send operations to the standard
Soroban host. Select the corresponding SDK wrapper even if two wire types
share a length.

| Use | SDK forms | Contract example |
| --- | --- | --- |
| Encode points | `Bls12381G1Affine`, `Bls12381G2Affine`, `Bn254G1Affine`, `Bn254G2Affine` | [Point parameters and byte views](tests/parity/representations/contract.rt) |
| Construct local field values | `Bls12381Fp`, `Bls12381Fp2` and `Bn254Fp` validate canonical fixed-width encodings | [Conversion and mapping](tests/parity/groups/contract.rt) |
| Construct local scalars | `Bls12381Fr` and `Bn254Fr` accept `from_u256` or `from_bytes` and reduce on entry | [Scalar conversions and service methods](tests/parity/scalars/contract.rt) |

Public point parameters and results use the SDK's `BytesN` representation.
A width check alone does not validate the point. Use the host operations
that enforce the checks your contract needs. Use `BytesN` or `U256` at the
public boundary for field elements and scalars, then construct the typed
local. The verifier treats the service results as external values and
makes no claim about the mathematics inside the host.

[Deployment](tests/parity/factory/contract.rt), [seeded randomness](tests/parity/random/contract.rt)
and [TTL extension](tests/parity/leases/contract.rt) have their own paired
contracts. The [method inventory](tests/parity/catalog.txt) maps each SDK
method to a runnable contract and export.

### Accounts that delegate authorization

The [account pair](tests/parity/account/contract.rt) implements
`CustomAccountInterface` on the contract struct. It imports the SDK's
`auth` declarations, includes `__check_auth` and exercises an actual signed
invocation. Contract builds use the [included auth types](src/soroban/stdlib/auth.rt).

A contract account can restrict which calls a second account may approve. The [delegating account](tests/fixtures/delegated_account.rt) checks the target and method inside `__check_auth`. It reads `custom_account::get_delegated_signers()`, checks that the expected delegate is the only signer, then calls `custom_account::delegate_auth(Delegate.get())`. The corresponding rule is `authorizes { custom_account::delegate_auth(Delegate) }`.

The [SDK test](tests/host/tests/probe/delegates.rs) constructs an `AddressWithDelegates` authorization entry. The host routes it to a [second account](tests/fixtures/account.rt) that checks two Ed25519 signatures. The signatures authorize this particular invocation, including the network, nonce and expiration ledger.

### Shared executable references

The [SDK-style registry](tests/fixtures/sdk_releases.rt) publishes a
Wasm hash with `env.executable_refs().set(&tag, &hash)`. The tag is a
`String` and the hash is a `BytesN<32>`. A tag and a persistent string
key can have the same text without sharing a value. In rules use
`executable_refs[tag]` for the optional hash.

Use `get`, `has`, `extend_ttl` and `extend_ttl_with_limits` on the
reference handle. The host permits replacing the hash. It does not
support deleting the tag. For an upgrade, call
`env.deployer().update_current_contract` with one of these arguments.

| Executable | Effect after a successful invocation |
| --- | --- |
| `ContractExecutable::Wasm(hash)` | The instance uses the named uploaded Wasm. |
| `ContractExecutable::ExternalRef(ContractExecutableRef { owner, tag })` | The instance follows the release selected by the publisher. |

The [SDK tests](tests/host/tests/sdk/releases.rs) exercise both paths,
including a subscriber using a native publisher. The
[alternative publisher](tests/fixtures/executable_refs.rt) uses
`#[executable_ref] static Release: Table<String, BytesN<32>>;` and
the low-level deployment operations.

- Use `deployer::create_external_ref_contract` to deploy a child that follows a tag.
- Use `deployer::update_current_contract_executable_ref` to make an existing instance follow a publisher's tag.

Changing one tag can change the code run by every subscriber. Restrict publishing to a trusted authority. The [host tests](tests/host/tests/releases/) check both kinds of subscriber, unauthorized publishing and rejection of an unknown Wasm hash.

### Protocol imports

For lower-level access, `host::<function>` uses the name and argument order from the [protocol 30 host catalog](https://github.com/stellar/rs-soroban-env/blob/v30.0.1/soroban-env-common/env.json). The compiler derives all production imports from the pinned Stellar dependency. Import support and proof semantics are separate. Raw storage, event, cross-contract and linear-memory operations require typed equivalents or `--unverified`.

## Proof boundaries

A [per-function check](README.md#verify-one-function) starts at one public
entry. It keeps local helper bodies in the proof and checks the independent
obligations of reachable public entries. An external client call checks the
caller’s declared effects and how it handles the response. Proving the
callee requires its own source and specification.

1. The [source projection](src/soroban/proof/projection.rs) emits total functions for Rattle and AnTT. It handles scalar equalities up to 128 bits, selected arithmetic and structural checks on effects. If both operands are known to be `Some`, it compares the values inside. Returning a stored value unmodified with `if let Some` and a literal fallback uses the same input as `unwrap_or`. Arithmetic in a branch still has its own obligation. The projection separates equalities joined by `&&` so each can be proved independently. For a rule such as `a == b || Balance[a] == old(Balance[a]) - n`, the arithmetic check evaluates the debit under distinct address keys. A separate `a != b || Balance[a] == old(Balance[a])` checks self-transfers. The projection specializes up to eight such address comparisons per phase. It keeps general disjunctions intact for the Wasm check. External values and unsupported numeric subexpressions become parameters. Inspect `model.rt` for the exact obligations.
2. The [Wasm decoder](src/soroban/backend/lift.rs) reconstructs the canonical bytes, rejects any mismatch and reads the actual method instructions. It interprets validated helper calls using the compiler's models. The [Z3 pass](src/soroban/proof/) checks typed guards, checked arithmetic including wide integers, aliases, postconditions and effect arguments on bounded paths. For a [terminal vector loop](#verifying-a-vector-loop), it checks the entry and the transition for an arbitrary item.
3. These checks trust the compiler's translations and helper semantics, the solver and the Soroban host. External returns are symbolic. The proof can require a particular call and reason about its result. It cannot prove the callee's implementation, signature validity, hash properties, available budget, fees, storage availability or a network outcome. The [SDK host tests](tests/README.md#stellar-sdk-host) exercise actual Wasm separately.

The [side-by-side tests](tests/parity/) run independently compiled Rust
and Rattle guests to check the compiler's assumptions. They can catch a
shared mistake in the emitter and its proof model. Neither proof covers
machine-level timing, memory access patterns or information leakage.

The two passes do not cover arbitrary loops, recursion, all Rust SDK operations or every business rule in another project. Timeouts, unknown solver results, unsupported proof constructs and unprovable claims block a verified build. A counterexample containing `address #N` uses an abstract identity. An iteration number identifies a possible step, without constructing the preceding calls.
