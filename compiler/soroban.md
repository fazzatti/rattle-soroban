# Typed Soroban contracts

Use this guide to write a `.rt` contract for **Stellar protocol 30**.
Start with the [examples](../examples/) or check the
[Stellar compatibility guide](compatibility.md) before porting Rust code.

To keep a Cargo project’s Rust syntax, dependency graph, macros and feature
selection, use the [explicit Rust SDK build](README.md#build-an-existing-rust-sdk-project).
Its output passes structural checks and carries no Rattle proof. The syntax
below describes the direct `.rt` compiler and its rules.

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
| Soroban surface | `#![soroban]` selects the typed compiler. It recognizes the contract declarations, value types, `Env` calls and a fixed set of SDK macros. A single `#![no_std]` header or a supported conditional `no_std` header also selects this dialect. |
| Verification extensions | Key-specific `reads` and `modifies`, event and authorization rules, `traps_if`, `#[view]` and `#[bounded]` describe Soroban behavior. [`conditions` and `apply`](#reuse-conditions) let methods share rules. These are Rattle Soroban extensions. |

The compiler emits Wasm directly and generates a [Rattle model](#proof-boundaries)
for the upstream prover. The SDK comparison uses Rust only in the
[test workspace](tests/README.md#stellar-sdk-host). A contract build never
invokes `rustc` on the contract.

The [ticket roster](../examples/roster/) starts with
`#![cfg_attr(not(test), no_std)]` so its native tests can use the same file
as a module. The direct compiler targets a non-test Wasm guest. It also
accepts `#![cfg_attr(target_arch = "wasm32", no_std)]` and
`#![cfg_attr(target_family = "wasm", no_std)]`. Use the migration command
to select Cargo features or evaluate more complex conditions.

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
| Collections | `Vec<T>`, `Map<K,V>`, tuples | Use `vec![&env, 1u32, 2]`, `map![&env, (key, value)]` and `(a, b)`. The contract specification allows up to 12 fields. [Local SDK conversions](#sdk-conversion-traits) accept 13. |
| Optional and fallible | `Option<T>`, `Result<T,E>` | `None` uses the void sentinel. Keep nested options and optional unit [local](#local-borrows-and-nested-results). Use `Error` or a declared contract error for `E` on the wire. |
| Host values | `Val`, `Error` | Erase a type with `value.into_val(&env)`. [Inspect a `Val`](#inspect-a-wire-value) with `is_void()`, `is_true()` or `is_false()`. Use a type annotation and `as_type()` for a runtime check. |
| User-defined values | `#[contracttype]`, `#[contracterror]` | Named and tuple structs, integer enums, tagged unions and contract error codes. Use `#[repr(u32)]` for numbered variants. |

### Inspect a wire value

Use the [SDK form](tests/parity/values/lib.rs) when diagnosing a contract
boundary. `Val::from_u32(7).to_val().get_payload()` gives `30064771076`
or `(7u64 << 32) | 4`. `Val::TRUE`, `FALSE`, `VOID` and the SDK's
`I32_*` and `U32_*` constants use the same canonical representation.
Try [the annotated guest](tests/parity/values/contract.rt).

```sh
rattle-soroban build compiler/tests/parity/values/contract.rt
```

Call `inspect(4, 4)` in the local host. Expect `(4, 4, false, true, true)`
for payload, numeric tag, object, well-formed shape and shallow equality.
`inspect(260, 4)` keeps tag `4` but fails both the shape and equality checks
because a reserved bit is set. A reserved tag maps to `127`. This dialect
represents `get_tag()` by its numeric `u32` code.

`is_good()` checks the structure of the 64 bits. It cannot establish that
a host object exists. Two handles may have equal contents and different
payloads. Never persist object handles or use shallow equality for
business-level comparisons. A verified build permits inspection of
`Val::from_payload(bits)` and recognizes an unchanged round trip through
`get_payload()`. A word constructed from arbitrary bits cannot be passed
to a host operation or returned as a live `Val` in a proof.

`Val::can_represent_scval_type` accepts a named `ScValType` case.
Use direct `ScVal` constructors with the value predicates. The compiler
handles scalar booleans and integers, including explicit 128-bit and
256-bit parts, errors, time points, durations, `Void`, ledger keys and
absent maps and vectors. A ledger key or an absent container returns
false. Constructor fields still execute in source order and can trap.
An unseen child of a variable-size XDR container cannot be checked this way.

### XDR constants and helpers

```sh
rattle-soroban build compiler/tests/parity/xdrparts/contract.rt
```

The [SDK fixture](tests/parity/xdrparts/lib.rs) calls all six
`xdr::int128_helpers` functions. `signed(-1, -1, 0)` returns
`(-1, u64::MAX, -18446744073709551616)`. The high half carries the
sign. The low half is always unsigned. The [host comparison](tests/parity/tests/xdrparts.rs)
also checks the generated integer constants, including the `r#const`
namespace, `VERSION` strings and literal file indexes into `XDR_FILES_SHA256`.

The same example's `constants()` returns the bit widths `I256::BITS` and
`U256::BITS` followed by the raw words for all ten associated constants
on `Val`. For example, `Val::U32_ZERO.to_val().get_payload()` returns
`4`, while the signed zero returns `5`. The last group holds `VOID`,
`TRUE` and `FALSE`, encoded as `(2, 1, 0)`.

Use `Name`, `Discriminant` and `Variants` with a known value or error
constructor, and `Enum` or `Union` bounds for static variant counts.
`Validate::validate(&ScVal::Vec(None)).is_err()` returns true. A nonce
key passes validation but cannot become a guest `Val`. These inspections
apply to directly constructed values and fixed metadata. They introduce
no new wire types or stored keys. For serializing SDK values use
[the conversion traits](#sdk-conversion-traits).

The SDK also exposes `VARIANTS` and `VARIANTS_STR` for `ScVal`, `ScError`,
their discriminants and `ScErrorCode`. Use a constant index to request
a name or cast a discriminant. `ScErrorCode::VARIANTS[3].name()` returns
`"MissingValue"`. The [wire error example](tests/parity/xdrparts/lib.rs)
uses the same tables to construct a storage error.

```rust
let raw: ScError = ScError::Contract(code);
let encoded = Val::from(&raw);
let owned = Val::from(raw);
let failure = Error::from(ScError::Storage(ScErrorCode::MissingValue));
let limit = Error::from(xdr::Error::DepthLimitExceeded);
```

The owned `ScError::Contract(code)` yields the same word. All 32 code
bits survive. An XDR depth or length limit becomes `Context/ExceededLimit`.
A malformed value such as `xdr::Error::Invalid` becomes `Value/InvalidInput`.
`ConversionError::from(xdr::Error::LengthLimitExceeded)` erases that
detail. Keep `ScError` and the supported unit variants of `xdr::Error` in
local variables or supply a constructor directly. `xdr::Error::from(failure)`
yields `Unsupported`. The original storage category is lost. The wire types,
stored entries and caller requirements stay the same.

An SDK `Error` parameter must have tag 3. The verifier uses that tag
without guessing its category or code. Returning a `Val` with tag 3 from
a public method signals failure even if the declared return type is
`Val`. A private helper can inspect that same word and recover. For
example, the rule on this echo excludes successful returns of errors.

```rust
#[contract]
pub fn forward(raw: Val) -> Val
    traps_if { raw.get_tag() == 3 }
{ raw }
```

### SDK specification bytes

The SDK generates functions such as `TokenFnSpec::spec_xdr_transfer()`
and `ContractContext::spec_xdr()`. Pass their byte arrays directly to
`Bytes::from_slice(&env, &ContractContext::spec_xdr())`. The SDK 30.1.0
context entry is 308 bytes. Build [all 36 examples](tests/parity/specs/contract.rt)
with `rattle-soroban build compiler/tests/parity/specs/contract.rt`. These
functions expose the SDK's original XDR, including its documentation
and type paths. They leave your own exported interface, storage keys
and callers unchanged. Reading the bytes never performs a token call.

For your own contracts, use `Self::spec_xdr_quote()` for an exported
function and `Award::spec_xdr()` for a declared type. The
[auction example](tests/parity/schemas/contract.rt) exposes both as
`Bytes`. `lot_type()` names `::reference_schemas::bidding::Award`.
Raw type names include the original crate and module path before the
SDK shortens names for the exported interface. The [comparison](tests/parity/tests/schemas.rs)
decodes these bytes independently. Use `#![crate_name = "reference_schemas"]`
to identify the crate in a standalone source that needs local type paths.
[Cargo migration](README.md#migrate-rust-source) can supply the name.
The getters return fixed arrays and also work in a constant with a literal
length, such as `const HOOK: [u8; 28] = Schemas::spec_xdr_implicit();`.
The length depends on the exact signature, name and documentation.

### Names, metadata and the contract interface

Imports and type aliases resolve within the supported dialect.
A concrete alias such as `type Count = u32;` exports the underlying
interface type. It does not change the storage key or value encoding.
An error enum may be named `Error`. Use `soroban_sdk::Error` for the host
type when both names occur together.

In a contract spec, `fn implicit()` has no outputs and
`fn explicit() -> ()` has one `Void` output. An alias for `()` also
declares a result. Both methods return a void word when invoked. The
difference matters to interface generation and compatibility checks.
Rust's raw spelling `r#match` exports `match`. In the [quote contract](tests/parity/keywords/lib.rs),
`match(7, 2)` produces the pairs `(size, 2)` and `(type, 7)` in that
order. The key is `type` even when the field is written `r#type`.
Generated bindings restore the escape for Rust keywords.

Every direct protocol 30 build writes two version entries in
`contractmetav0`, even without a `contractmeta!` declaration.

| Key | Value |
| --- | --- |
| `rattlever` | The Rattle compiler package version printed by `rattle-soroban --version`. |
| `sdkcompat` | The Soroban Rust SDK release the direct compiler targets, currently `30.1.0`. |

Both keys are reserved. The compiler writes them in this order, then
writes your entries in key order. A build with `--unverified` carries
the same labels. To establish verification, check the proof for the
exact Wasm hash. A change to either label changes that hash.

The protocol requirement lives in `contractenvmetav0`. Documentation
on public functions, types and events travels with their declarations
in `contractspecv0`. For example, the [journal](tests/parity/journal/contract.rt)
records the documentation for `credit` there and the contract description
in `contractmetav0`.

Use `contractmeta!(key = "description", val = "Ledger credits");` to add a
key and value to `contractmetav0`. Keep the key literal. For a deterministic
computed value, use `concat!` and `stringify!` as in the
[journal](tests/parity/journal/contract.rt).

```rust
contractmeta!(key = "schema", val = concat!(stringify!(Receipt), "-v", 2));
```

The metadata value is `Receipt-v2`. This creates no storage entry and
takes no caller input. The direct compiler leaves environment and file
macros in metadata to the SDK build. The same example shows how the
compiler selects types and events for `contractspecv0`.
Unused declarations can disappear from the published interface. This
affects generated bindings, even when the executable and stored data are
unchanged. Check the generated `interface` when upgrading an existing contract.

### Modules, traits and generic helpers

Rust lint levels on declarations such as `#[allow(dead_code)]` on an
SDK client trait do not create extra SDK options. You can keep
`allow`, `expect`, `warn`, `deny` and `forbid` in parenthesized form
alongside the SDK attributes. The direct compiler does not run Rust
lints. It still uses item documentation for the public specification.
Changing just a lint level leaves the Wasm, stored data and callers
unchanged. Use Rust or Clippy to check the lint settings.

Group helpers and data types with inline `mod` declarations. Use
`crate::`, `self::` and `super::` paths, grouped imports, aliases and
local re-exports. The [pricing pair](tests/parity/modules/contract.rt)
gives both regions a function named `units` and a constant named `MIN`.
For three units the local and remote quotes are 3 and 8. The two helpers
have separate definitions. No keys or additional methods reach the host.
Keep exported names and data types unique across the contract. Keep the
final identifier `Env` on an entry point, including `sdk::Env`. The SDK
recognizes the implicit environment by this spelling. Use
[`migrate`](README.md#migrate-rust-source) to inline a Rust crate's
external modules and local path dependencies first.

The [order client](tests/parity/traits/contract.rt) uses `#[contractclient]`,
`#[contractargs]` and `#[contractspecfn]` on an implementation block.
Only public methods or methods of the implemented trait participate.
`#[contractimpl]` can include concrete associated constants and associated
type definitions. The compiler resolves `Self::Order` and aliases such as
`Units = u32` before checking the signature. Keep references consistent.
Changing a literal `Result` return into an alias can still affect the
[generated client](#nested-call-results).

`order(target, 101)` returns 100, a vector containing `101u32` and the
encoded specification of `reserve`. Its `calls` clause is a Rattle rule.
The caller makes one external call and stores nothing. The generated
helpers add no exports of their own. Write methods directly inside
an annotated Rust block so the SDK can see each declaration. A macro
can still generate a whole implementation or run inside a method body.

Several `#[contract]` structs can contribute methods to a single Wasm
module. Each has its own generated `Client`, `Args` and `Self` scope.
Names for exported methods must be unique across the module, including
`__constructor`. Keep associated helper names unique as well. A local
`#[contractclient]` trait can supply the signature for `#[contractimpl]
impl Trait for Contract`. The [Stellar tests](tests/parity/tests/stellar/lifecycle.rs)
use three instances of one module. `call_b(b, c)` permits B to call C
on behalf of A. A direct call to C without the required approval fails.
All methods in an instance share its address and ledger state. Adding
a contract struct does not create an independent storage domain.

```rust
#[contracttrait]
pub trait Policy {
    fn limit() -> u32;
    fn available(used: u32) -> u32
        ensures { result <= 32 }
    {
        Self::limit().saturating_sub(used)
    }
}

#[contractimpl(contracttrait)]
impl Policy for Shop {
    fn limit() -> u32 ensures { result == 32 } { 32 }
}
```

Declare `Shop` with `#[contract]`. A call to `available(9)` returns 23
without a ledger write. With `#[contractimpl]` alone only the explicit
implementations are exported. The inherited method can still be called
from inside the contract. Changing the attribute can therefore change
the client interface. The [schedule pair](tests/parity/traits/contract.rt)
also overrides a default. Local traits use concrete static method
signatures. Inheritance and general dynamic dispatch are outside this dialect.

A concrete `#[contracttrait]` can define a constant that each implementation
may override. Inherited methods and their proof clauses see the same value.

```rust
#[contracttrait]
pub trait Bundles {
    const SCALE: u32 = 100;
    fn batches(n: u32) -> u32
        ensures { result == n / Self::SCALE }
    {
        n / Self::SCALE
    }
}

#[contractimpl(contracttrait)]
impl Bundles for Shop {
    const SCALE: u32 = 10;
}
```

`Shop::batches(999)` returns 99. Removing the override gives 9. The
[warehouse guest](tests/host/tests/values/wire/owned_handles.rs) uses
`<Self as Bundles>::SCALE` to distinguish this setting from an inherent
constant and another trait's setting. Constants have no client or spec entry.
An implementation of a local `#[contractclient]` or `#[contractargs]` trait
also supplies any constants declared without a default. Use the declared
type or a concrete alias and a closed initializer such as literal
arithmetic. The compiler checks these initializers even when no method
reads them.

#### Import SDK items

Use explicit imports such as `use soroban_sdk::auth::ContractContext;`
or a qualified type path. The [routing guest](tests/parity/routing/lib.rs)
takes `soroban_sdk::auth::ContractContext` directly. Its `selector` returns
the context's method symbol. `code_owner` returns the reference owner's
address for `ContractExecutable::ExternalRef` and `None` for a Wasm hash.
Neither call reads contract state.

Wildcard imports work on the SDK root and supported guest modules,
including `auth`, `token`, `events` and `prng`. An ambiguous name such as
`Duration` from both the SDK root and `xdr` needs an explicit import.
An active local definition and an SDK definition cannot both own the
same emitted type name. The parser diagnoses this collision so callers
do not silently receive an unrelated layout. Native `testutils` remain
outside guest code.

#### Use a local name for the SDK

```rust
#![dialect(Rust)]
#![soroban]
use soroban_sdk as sdk;

#[sdk::contract(crate_path = "sdk")]
pub struct Price;

#[sdk::contractimpl(crate_path = "sdk")]
impl Price {
    pub fn cents() -> u32
        ensures { result == 250 }
    {
        250
    }
}
```

`cents()` returns 250 without a ledger access. The same option works on
`contracttype`, `contracterror` and `contractevent`. The name must
resolve to the SDK in that module. It can be an alias or a re-export.
It cannot point at an unrelated crate or the SDK's token submodule.
This changes only source resolution. Existing caller arguments, event
topics, stored values and the resulting Wasm stay the same. The
[journal example](tests/parity/journal/contract.rt) uses all five forms.

#### Build a trait interface without calling a contract

`#[contracttrait]` generates `PolicyClient`, `PolicyArgs` and `PolicySpec`
for the trait above. Use `PolicyArgs::available(&9)` to construct the
arguments and `PolicySpec::spec_xdr_available()` to inspect the declaration.
Argument names and documentation come from the trait. The implementing
contract can have different parameter names and documentation in its own
specification.

The [interface example](tests/parity/traits/contract.rt) renames these
helpers inside a module with `client_name`, `args_name` and `spec_name`.
It uses `crate_path = "soroban_sdk"` and `spec_export = false`. The same
example puts `#[contractspecfn(name = "SetupSpec", export = false)]`,
`#[contractargs(name = "SetupArgs")]` and
`#[contractclient(name = "SetupClient")]` on one trait. Declare
`pub struct SetupSpec;` for that standalone specification helper.
`SetupArgs::__constructor(&7)` builds the one-element tuple for deployment.
A generated client exposes the deployed address and skips reserved
callbacks, including the constructor. The argument and specification
helpers still expose them.

Calling `setup(7)` returns two vectors containing 7. Neither constructor
execution nor a ledger write occurs. For interface-only methods, keep the
helpers local. Exporting those declarations would advertise functions
without a callable body. The direct compiler rejects that combination.

```rust
type Pair<L, R> = (L, R);

fn low<T: Ord>(a: T, b: T) -> T { a.min(b) }

fn cap<const MAX: u32>(amount: u32) -> u32 { amount.min(MAX) }
```

`low(8u32, 3u32)` and `cap::<3>(8)` both yield 3. The compiler substitutes
inferred or explicit types and constants before lowering a helper. Every
concrete call with the same substitutions shares one function. Its body
and effects enter the caller’s proof. A `Pair<u32, i64>` parameter has
the wire format of `(u32, i64)`. [More examples](tests/parity/generics/contract.rt)
include implicit types in a callback, `BytesN<N>` widths, a `where` clause
and a generic SDK collection. Use type parameters and `u32` or Wasm32
`usize` constants on private functions and aliases. Exports stay concrete.
The supported bounds cover common value traits, same-type arithmetic
and conversions between SDK values and `Val`. Specialization checks
operations on the selected types. It does not implement Rust's general
trait solver or borrow checker. At most 256 specializations are admitted.

A generic storage reader can spell out the SDK's error bound.

```rust
use core::fmt::Debug;
use soroban_sdk::{storage::Persistent, Env, IntoVal, TryFromVal, Val};

fn read<K, V>(s: &Persistent, key: &K) -> Option<V>
where
    K: IntoVal<Env, Val>,
    V: TryFromVal<Env, Val>,
    V::Error: Debug,
{
    s.get(key)
}
```

Bind `let entries = e.storage().persistent();` in the caller.
Use `read::<_, u32>(&entries, &key)` or infer `V` from `let n: Option<u32>`.
The bound refers specifically to the error of `TryFromVal<Env, Val>`.
Spell it as `<V as TryFromVal<Env, Val>>::Error: Debug` if another trait
also defines `Error`. Other projected bounds need separate support.
The [Rust guest](tests/parity/compat/lib.rs) calls this helper before
and after a write. The [Rattle rules](tests/parity/compat/contract.rt)
check both the result and final storage. `verify_read(39, 7)` returns
`true` and replaces the persistent value under `39u32` with `7u32`.
It removes the old value first and has no authorization check. Use it
only on an isolated test contract.

### Local methods and constructors

A plain Rust struct can keep several values together inside a call. Use
`#[contracttype]` on records that belong in the ABI or ledger. Put public
contract entry points in `#[contractimpl]`. An inherent method on a value
is never exported just because its visibility is `pub`.

```rust
struct Budget { available: u32, attempts: u32 }

impl Budget {
    fn debit(&mut self, amount: u32) -> Option<u32> {
        self.attempts += 1;
        self.available = self.available.checked_sub(amount)?;
        Some(self.available)
    }
}
```

In the [SDK example](tests/parity/receivers/lib.rs), `spend(16, 19, 4)`
first attempts to debit 19. It fails and the increment remains visible.
The next debit uses the smaller of 4 and 16. The export returns
`(Receipt { left: 12, attempts: 2 }, false)`. The
[annotated version](tests/parity/receivers/contract.rt) checks both the
number of attempts and the acceptance condition. The counter is local.
There are no writes to contract storage.

Define associated functions, or methods with `self`, `mut self`, `&self`
and `&mut self`. The compiler resolves calls using the concrete receiver.
A mutable call reserves its place, evaluates arguments once in order and
writes back even through a local `?`. A contract failure still rolls back
the invocation. The compiler can replace nonescaping tuples and plain
records with individual locals. Initializers run in written order even
when that differs from the declaration order. The compiler retains
aggregate representations where a value crosses a call boundary.

### Private types and dispatch

Use a private record to share an algorithm across local types. The
[revision example](tests/parity/revisions/lib.rs) keeps the previous
value and the new one. For `update(7, 9, true)` it returns
`(7, 9, false, true)`. Both the `u32` and `bool` instances use the same
method body. A `History<T, const N: usize>` also keeps its length at
specialization time. `choose(7, 9, 1)` returns `9`.

The [debit example](tests/parity/dispatch/lib.rs) shares one implementation
of `spend` across two accounts. The default limit is 10 and the reserve
overrides it with 3. Starting from 12 and requesting 8 leaves `(4, 9)`.
The compiler resolves each concrete implementation for a bound such as
`T: Debit`, an inherent method, `Debit::spend` or a qualified
`<T as Debit>::spend`. Implementations must agree with the trait's
signature and resolve uniquely. These calls do not create a dynamic
dispatch table or a cross-contract invocation.

A local enum can track which fields a calculation may use. The
[ticket example](tests/parity/tickets/lib.rs) uses a mutable pattern for
a redeemable ticket. `settle(9, 4, 1)` returns `(5, 4)`. A frozen ticket
gives `(9, 0)` instead. Only the selected variant contributes payload
constraints to a proof. A fieldless enum can specify integer discriminants
and derive `Default` with one default unit variant. Here
`status(true, true)` returns `8`. The [parcel example](tests/parity/parcels/lib.rs)
uses a generic slot and a private tree held through a vector. Its
`select(4, 7, true)` returns `(7, true)`. A recursive field stored directly
by value would require an infinite layout and is rejected.

A private trait can declare `type Item;`. Its methods can use
`Self::Item`. Outside the trait use `S::Item` or `<S as Slot>::Item`
on a bounded parameter. The [slot example](tests/parity/slots/lib.rs)
shares `replace` between a balance and a switch. The increment helper
uses `S: Slot<Item = u32>`. For `credit(7, 5)` the caller gets `(7, 12)`.
For `activate(false)` it gets `(false, true)`. A projection on a concrete
non-generic owner can appear in a type alias. Declare the item without
parameters, bounds or a default. Keep associated types off SDK contract
traits and client interfaces.

For recursive local data put an indirection between successive values.
The [chain example](tests/parity/chains/lib.rs) uses `More(T, Box<Self>)`
and `Done`. Given `follow(4, 7, true)`, consuming the first link exposes
the second and returns `7`. `revise(4, 7, false)` leaves the head at `4`.
`alloc::boxed::Box` supports local construction, dereferencing and owned
receivers. This finite representation does not enable recursive function
proofs or a general heap.

These types stay inside the call. The caller sees only exported results.
Use an SDK `#[contracttype]` type for shared records and stored values.
None of the examples above reads or writes ledger state.

### Local declarative macros

The [Rust SDK guest](tests/parity/macros/lib.rs) generates fee functions
from literal schedules and uses the following local definition.

```rust
macro_rules! total {
    ($($part:expr),* $(,)?) => {{
        let mut subtotal = 0u32;
        $(subtotal = subtotal.saturating_add($part);)*
        subtotal
    }};
}
```

For `fees(10, 4)`, the expansion adds the caller's `subtotal`, the extra
charge and 2. The result is `(13, 5, 10)` after the two fees. The local
name inside the macro does not overwrite the caller's argument. The
[proof guest](tests/parity/macros/contract.rt) also expands an SDK
storage call. Starting from empty storage, `record(7)` then `record(3)`
leave 7 under the instance symbol `high`. This public maximum accepts
updates from anyone. Its Rattle `reads` and `modifies` rules still apply.

Use unqualified calls to local `macro_rules!` definitions. The first
matching arm wins. Patterns can bind identifiers, token trees, literals,
expressions, blocks, types, paths, items, patterns, statements, lifetimes,
visibility and metadata. Repetition supports `*`, `+` and `?`, nesting and
separators. Use `$crate` for a path rooted in the defining crate.
Generated code goes through ordinary name, type, effect and proof checks.
Keep `contractfile!` and `contractimport!` explicit outside the template.

A source with local definitions has limits of 262,144 weighted input
tokens, 65,536 weighted expansion tokens, 256 invocations, 40 levels
of nesting and 1,048,576 matching steps. Rust's complete fragment,
ambiguity and hygiene rules are outside this implementation. Use the
[SDK build](README.md#build-an-existing-rust-sdk-project) for exported
macros, generated macro definitions or arbitrary procedural macros.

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

Tagged enum variants decode differently. The SDK rejects extra fields
before reading the payload, then decodes required fields from left to
right. In [`Update::Set(Offer, u32)`](tests/parity/literals/contract.rt),
a missing number with a valid offer gives a conversion error. If the
offer has an unknown variant name, the host first aborts its symbol
lookup with `Value/MissingValue`. [The regression](tests/parity/tests/literals.rs)
checks both outcomes and the case with surplus fields.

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

For example, [`a.checked_rem(b)`](tests/parity/arithmetic/contract.rt)
on `i128` returns `Some(-1)` for `(-7, 3)` and `None` for `(i128::MIN, -1)`.
The compiler divides primitive `i128` and `u128` values using Wasm
64-bit operations. With a positive divisor magnitude below `2^63`, a
nonzero high remainder lets the divider consume several low bits in
one [native division step](tests/compiler_proofs/wide/division/digits.rs).
For larger divisors it [skips leading zero quotient bits](tests/compiler_proofs/wide/division/round.rs).
At most 64 steps remain. Inputs and results still use the SDK's immediate
or object representation.
There is no temporary `I256` or `U256` object for this division, no
storage access and no change to the client signature. Explicit SDK
`I256` and `U256` operations still use the host.

| Operation | Behavior |
| --- | --- |
| `checked_add`, `checked_sub`, `checked_mul`, `checked_div` and `checked_rem` | Return an option. In particular, signed `MIN % -1` traps while `checked_rem` gives `None`. |
| `as` between supported primitive integers | Narrowing discards high bits. Widening a negative signed value extends its sign. This can change an amount silently. |
| `checked_shl` and `checked_shr` | Check the shift count against the bit width, including when result bits are discarded. |
| `strict_*` | Trap on arithmetic overflow, even for a negation or a shift with an out-of-range count. |
| `wrapping_*` and `overflowing_*` | Keep the low bits or masked shift count. The latter returns an overflow flag as well. Division by zero still traps. |
| `saturating_*` | Clamp to the nearest representable endpoint, including mixed signedness, signed absolute value and division overflow. |
| `pow` and `checked_pow` | Use a `u32` exponent. A checked primitive power returns `None` on overflow. |

The [amounts example](tests/parity/amounts/contract.rt) returns three
views of one multiplication. `scale(i128::MAX, 2)` returns
`(None, -2, i128::MAX)`. A failed checked operation leaves the other
fields independent. Eligible combinations can share the decoded operands
and reuse a successful product. A supplied `unwrap_or` expression still
runs eagerly. No field, storage key or argument type changes.

`n as u8` takes the low byte for byte operations. Use a checked conversion
such as `I256::to_i128` when losing high bits would be an error. See the
[boundary cases](compatibility.md#integer-porting-checks), [paired methods](tests/parity/limits/contract.rt)
and [vault rounding rules](../examples/vault/vault.rt).

The [integer cases](tests/integer_methods/methods.tsv) cover safe stable
inherent methods for all twelve Rust 1.96.0 primitive integer types.
The receiver and arguments evaluate once in source order.

`i8`, `u8`, `i16` and `u16` have their own bounds inside a function. For
example, `(255u32 as u8).checked_add(1)` gives `None`. A wrapping addition
gives zero. `usize` and `isize` have 32 bits on Wasm. Keep exported
arguments and persisted fields in Soroban types. A cast to `u32` or
`i32` can carry a narrow result across that boundary. Use
[the generated guests](tests/integer_methods/) to try each operation.

Byte literals such as `b'A'` support the Rust ASCII predicates, case
conversion, `eq_ignore_ascii_case` and in-place case changes on mutable
locals. `b'A'.to_ascii_lowercase()` gives `b'a'`. Use `count`, `len`,
`next`, `next_back`, `last` or `nth` directly on `escape_ascii()`.
For example, `0xffu8.escape_ascii().nth(2)` gives `Some(b'f')`.
These local operations do not alter contract storage.

* `(-7i32).div_euclid(3)` is `-3`. `7u32.div_ceil(3)` is `3`.
  `i32::MIN.abs_diff(i32::MAX)` is `u32::MAX`. A midpoint rounds toward
  zero without overflowing. For example, `(-3i128).midpoint(2)` gives
  zero. `clamp` rejects inverted bounds.
* Rotations wrap the count to the width of the receiver.
  `1u128.rotate_right(64)` is `1u128 << 64` and rotating twice by
  that amount restores the input. The compiler operates directly on
  the two words, including when the result needs a Soroban object.
* `120u32.isqrt()` returns `10`. Signed `checked_isqrt` handles a negative
  input with `None`. [Wide roots](tests/compiler_proofs/wide/root.rs)
  use decreasing Newton estimates on one 64-bit word. At 128 bits
  the compiler shifts by an even number of bits, computes another
  base-2³² digit and keeps the 65th candidate bit until correction.
  Logarithms need a positive number and base at least
  two. Checked variants preserve the failure as `None`. In
  `(1u128 << 65).ilog(2)` the answer is `65`. For wide integers and a
  base that fits 64 bits, the compiler computes the largest safe upper
  word once and checks the carry from the lower product at each step.
* `u64::MAX.carrying_add(0, true)` gives `(0, true)`.
  `7u128.borrowing_sub(u128::MAX, true)` gives `(7, true)`. The Boolean
  records a crossing even when the low word returns to its starting value.
  On unsigned primitives through `u128`, including `usize`, the compiler
  can compute the selected fields directly in Wasm after evaluating the
  receiver and arguments once in order. Code that observes relative
  Soroban handles retains the original numeric allocations. The
  [instruction proofs](tests/compiler_proofs/wide/carry/sum.rs) check
  the returned words and host calls against widened arithmetic.
* `carrying_mul_add`
  returns the low and high words of the full unsigned product plus both
  addends. For example, `255u8.carrying_mul_add(255, 254, 255)` returns
  `(254, 255)`. Omitting the last addend with `255u8.carrying_mul(255, 254)`
  gives `(255, 254)`. The compiler evaluates the operands once in order,
  even when a pattern discards one word. Both operations support unsigned
  primitive widths through `u128`, including the guest's 32-bit `usize`.
  Neither operation needs a wider SDK integer to hold its intermediate.
  [The executable examples](tests/typed/primitive.rs) also cover a trap
  in an argument whose output would otherwise be unused.
* `u32::from(true)` and `true as u32` give `1`.
* `rotate_left` and `rotate_right` keep all bits. `unbounded_shr` sign
  fills signed words for counts at or above the width. Leading, trailing
  and population counts return `u32`. `from_ne_bytes` and `to_ne_bytes`
  use Wasm's little-endian order on every compiler host. A byte array
  of length `N` shares the representation of `BytesN<N>`. See [fixed arrays](#fixed-arrays).
* `u32::from_str_radix("3f", 16).ok()` returns `Some(63)`. Both the
  input text and the base may be computed at runtime. Passing a base
  outside `2..=36` traps. Invalid digits and out-of-range results produce
  a local conversion error. See [numbers and parsing](#numbers-and-parsing).

These operations introduce no storage migration. Choose explicit integer
widths for persisted amounts. A change from a trapping operation to one
that saturates or wraps can turn an aborted call into a committed write.

### Collections and bytes

Inside an SDK `#[contractimpl]`, bind an editable collection with `let mut`. `items.push_back(value)` and
`balances.set(owner, amount)` update the local value, leaving earlier
clones unchanged. The last value wins for a repeated key in a map literal.
The standalone Rattle shorthand `#[contract] pub fn` uses a functional
style for SDK collections. For example, return `items.push_back(value)`
to keep the new vector. A discarded result leaves `items` unchanged.
Use the SDK form when porting in-place updates.

Within an SDK implementation, `Bytes` and `BytesN` accessors and
iterators yield `u8`. The [octets example](tests/host/tests/values/wire/storage_order.rs)
infers a four-byte array and passes it to `u32::from_be_bytes`. With
`[0xff, 0, 1, 0]` the decoded word is `0xff000100` and adding one to
the first byte with `wrapping_add` gives zero. Use `as u32` for a public
return value. The host still carries a byte as a tagged 32-bit integer.
The standalone shorthand and numeric proof expressions keep that width.

The first insertion can supply an empty SDK collection’s types.
For example, an [inventory bin](tests/host/tests/values/inferred/guest.rs)
records a product identifier and a signed quantity.

```rust
pub fn receive(e: Env, id: u32, units: i64) -> (u32, i64) {
    let mut ids = Vec::new(&e);
    let mut amounts = map![&e];
    ids.push_back(id);
    amounts.set(id, units);
    (ids.get(0).unwrap(), amounts.get(id).unwrap())
}
```

With `id = 27` and `units = 8`, this returns `(27, 8)`. Both collections
are local. There are no ledger writes. The same inference works with
`vec![&e]`, `Map::new(&e)` and empty array literals supplied to
`from_array`, `Vec::from_iter` or `Vec::from_slice` (pass `&[]` for a
slice). Use a concrete type such as
`Map::<u32, i64>::new(&e)` when no insertion or expected type settles
the types. An untyped integer can default to `i32`. Give it a suffix
when inserting a different type. Later edits must agree.

- Use `get` for an optional lookup or `get_unchecked` to trap on absence.
  `try_get` and the [fallible iteration methods](tests/parity/fallible/contract.rt)
  let you distinguish a missing entry from a conversion failure.
- `Vec::from_slice(&e, &buffer)` and `ids.extend_from_slice(&buffer)`
  accept an `alloc::vec::Vec<T>` by borrow. They copy the current elements.
  Later changes to the buffer leave the SDK vector unchanged. In the
  [ID example](tests/host/tests/values/heap_slice/guest.rs), collecting
  `[n, 2]` twice and appending the buffer after a push gives
  `[n, 2, n, 2, n, 2, 7]`. The elements must have the SDK vector's type.
- For four-byte identifiers, [the byte word example](tests/host/tests/values/wire/byte_words.rs)
  uses `Vec<[u8; 4]>` and `Map<[u8; 4], [u8; 4]>` locally. Converting
  a `Val` to a vector checks the container. Only a selected element
  needs to be four bytes. A normal read traps on the wrong width.
  `try_get` reports `Value/UnexpectedSize` for a short or long byte
  object and `Value/UnexpectedType` for another tag. With an optional
  element, `Ok(None)` means no item and `Ok(Some(None))` means a
  present item whose value was `Void`. Spell the public type as
  `Vec<BytesN<4>>` when every element must be four bytes.
  The same rule applies to local tuple fields. In a
  [row of the byte journal](tests/host/tests/values/wire/byte_words.rs)
  such as `(id, (Some(next), count))`, the first invalid field determines
  the error. A short `id` gives `UnexpectedSize` even when `next` has
  the wrong tag. A failed `try_pop_back()` keeps the row. The tuple is
  an SDK vector on the wire and requires no change to existing data.
  Retyping a `Vec<Val>` does not inspect every member. Reading a tuple
  checks its arity and then its fields in order. In a
  [fixed-width row](tests/sdk_syntax/collection_words.rs), the width
  check on an optional byte field applies only if it is present.
- A [page index](tests/host/tests/values/wire/storage_order.rs) can use
  `Map<u32, Vec<[u8; 4]>>` locally and in SDK storage. Reading the map
  does not decode every page. `pages.try_get(key)` checks the selected
  vector's tag. In the `Ok(Some(row))` arm, `row.try_get(index)` checks
  the selected cell's tag and width. A missing page and a missing cell
  each give `Ok(None)` at their own lookup. Use `Map<u32, Vec<BytesN<4>>>`
  in a public contract signature.
- Use `items.remove(index);` to tolerate a missing item or
  `items.remove(index).is_some()` to test removal directly. Use
  `remove_unchecked` if the item must exist. You can retain the local
  `Option<()>` and inspect it later. After `let done = v.remove(0);`
  on a one-element vector, `v.is_empty() && done.is_some()` is true.
  The unit option has no unambiguous wire encoding. Return or store
  the boolean. An in-memory removal does not delete a ledger entry.
- `bytes!` and `bytesn!` preserve leading zero bytes in literals.
  [Buffer operations](tests/parity/buffer/contract.rt) include slicing and
  copying. [Fixed-width values](tests/parity/fixed/contract.rt) carry their
  byte length in the type. [Vectors](tests/parity/vectors/contract.rt) and
  [maps](tests/parity/maps/contract.rt) demonstrate iteration and editing.

`Bytes::slice` and `Vec::slice` accept SDK `RangeBounds<u32>` forms.
For the [byte example](tests/parity/buffer/lib.rs), import
`core::ops::Bound::{Excluded, Included}` and use a pair.

```rust
let edge = (Excluded(start), Included(end));
data.slice(edge)
```

`trim(b"abcd", 0, 2)` selects `b"bc"`. The start and end expressions run
once when constructing the pair. Adding one to an excluded start or
included end must fit `u32`. Reversed or out-of-bounds slices can trap.
[The vector guest](tests/parity/vectors/lib.rs) advances a saved inclusive
range before slicing. `rest([9, 2, 6, 1], 0, 2)` returns `[2, 6]`.
At `start == end` the first `next()` exhausts the range, so the slice
is empty. Cloning a saved range copies its current position. The compiler
supports the standard range forms and pairs of owned or borrowed bounds.
Arbitrary user-defined implementations require the SDK build. Neither
operation writes to storage or requires authorization.

Append a computed byte array with `Bytes::extend_from_slice` or
`Bytes::extend_from_array`. For example, in a method taking `e: Env`
and two `u32` arguments, build a packet with a one-byte type tag.

```rust
let mut data = Bytes::from_slice(&e, &[42u8]);
let tail = [a as u8, b as u8];
data.extend_from_slice(&tail);
data
```

For `a = 257` and `b = 511` the result is `[42, 1, 255]`. The
[packet checks](tests/sdk_syntax/byte_conversions.rs) change the original
array after the append. That edit leaves the packet unchanged. A computed
array such as `[a as u8; 256]` may contain at most 256 elements.

Use `copy_from_slice` to overwrite part of a buffer. In the
[patch example](tests/parity/buffer/lib.rs), the temporary buffer exposes
only initialized bytes.

```rust
let temp = patch.to_buffer::<8>();
let mut output = input;
output.copy_from_slice(i, temp.as_slice());
output
```

Given `b"abcde"`, offset 1 and `b"\0\xff"`, the result is `b"a\0\xffde"`.
A gap after the original end fills with zeros. Copying an empty slice
at offset 3 into `b"A"` gives `b"A\0\0"`. A patch longer than eight bytes
fails at `to_buffer`. An end position outside `u32` traps. Bound the
offset to control memory costs. This method has no storage effects or
authorization requests. Keep the temporary `BytesBuffer` local. Use
`as_slice()` or `borrow()` to obtain the shared view. A dynamic copy can
require scratch memory in Wasm. The proof assumes adequate resources.

The [prefix example](tests/parity/buffer/lib.rs) uses a borrowed range
directly on a byte literal. With an empty destination,
`output.copy_from_slice(0, &b"SORO"[..len as usize])` gives `b"SO"` for
`len = 2`. The maximum is four. A larger endpoint fails before the copy.
This operation changes only the local buffer and requires no authorization.

`Bytes::insert_from_array::<2>` inserts both bytes and shifts the suffix.
`output.extend_from_array::<2>(&[1, 2])` appends both bytes. Vector
extension by array takes the array by value, as in
`items.extend_from_array::<1>([4u32])`. The number must match the array
length. A direct call with the inferred length works too.

Soroban encodes `None` as void and `Err` as an error value. Wrapping a
dynamic void in `Some` or an error in `Ok` traps. If a `Vec<Val>` or
`Map<K, Val>` can contain void, check the length or key before indexing.
An optional lookup of a present void entry traps to keep it distinct from
an absent entry.

### Static Ethereum ABI packets

Use `alloy-sol-types` with `default-features = false` and the SDK's
`alloc` feature for the [Rust example](tests/parity/wallet/lib.rs).
The Rust workspace pins version 1.3.1. Each field fills one 32-byte
word in declaration order.

```rust
use alloy_sol_types::{sol, SolValue};
sol! {
    struct Quote {
        bytes32 sender;
        uint256 available;
        bytes32 receiver;
        uint256 previous;
        uint256 amount;
    }
}
```

In `preview`, `Bytes::copy_into_slice` fills a mutable window after a
one-byte prefix. The destination length must match. Bytes outside the
window keep their values. `Quote::abi_decode` reads the first 160 bytes.
The example accepts up to 32 trailing bytes. It reports a short or oversized
packet as a contract error. The reply uses `abi_encode` on a second record.
With 9 available, 3 previously credited and an amount of 4, the reply has
four words containing the receiver, 7, the sender and 5. It moves no
funds and stores no balances. The [paired checks](tests/parity/tests/wallet.rs)
use an independent calculation by byte.

The native compiler accepts static `sol!` structs with 1 to 60 fields of
type `bytes32`, `uint` or `uint256`. A decoder allows trailing bytes.
Unsigned addition and subtraction, including compound assignment, wrap
modulo 2²⁵⁶. The [Rattle example](tests/parity/wallet/contract.rt) states
both residues using mathematical integers. Use ordinary SDK types at the
contract boundary. Arbitrary Alloy macros, dynamic fields and packed
encoding require the full Rust SDK path.

## Functions and storage

Put `#[contract]` on an empty struct such as `struct Desk;` or
`struct Desk {}` and `#[contractimpl]` on its `impl` block.
Public methods become entry points. You can split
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

In an on-chain guest, `Env::default()` refers to the current invocation.
An injected `e: Env` and a default handle share storage and ledger state.
The [state contract](tests/parity/state/contract.rt) calls `ambient(7)`
to write 7 and increment it via the other handle. It returns
`(7, 8, ledger_sequence)`. A later `ambient_read()` has no environment
parameter and returns 8. Incrementing `u32::MAX` traps and rolls back
the first write as well. Native Rust tests use their own test environment.
You can also bind `let guest: Env = Default::default();`. Use a direct
constructor or the injected handle. A function returning a new environment
cannot supply a contract argument.

### Borrow an SDK argument

Use `seller: &Address` to authorize a seller and pass the same address
to an event. Use `units: &u32` and return `*units` to return the amount.
The SDK wrapper decodes ordinary `Address` and `u32` arguments. Clients
keep the same argument types and the ledger stores no references.

The [sale example](tests/parity/eventmaps/contract.rt) uses
`impl<'a> History` and shares the lifetime of two inputs with a local
event. A public SDK method may also elide the lifetime. Keep references
immutable, use concrete contract types and return owned values. A
mutable input or a borrowed result cannot cross this boundary.

### Call a private helper

Call private helpers with `Self::helper(&env, value)`. A helper may
take shared references such as `&Address`. For a private `&mut T` parameter
pass a local or a projection of it with `&mut`. Give each exclusive
argument a different owner. The helper writes through the reference at each
assignment. A `return` or `?` exits the helper, keeping any preceding
changes. See [the SDK transfer](tests/parity/directory/lib.rs) and
[the caller's Rattle clauses](tests/parity/directory/contract.rt).
`shift(3, 1, 2)` returns `(1, 3, true)`. `shift(1, u32::MAX, 1)` returns
`(1, u32::MAX, false)` because both checks precede the debit. The example
does no ledger I/O. Adding a private helper preserves the interface.

Private helpers can borrow a known SDK service or client. The
[generic reader](#modules-traits-and-generic-helpers) takes `&Persistent`.
The [treasury](tests/parity/tokens/lib.rs) passes a client to a helper.

```rust
fn amount(c: &TokenClient<'_>, who: &Address) -> i128 {
    c.balance(who)
}
```

Use `let t = TokenClient::new(&e, &asset);` followed by `amount(&t, &owner)`.
In `balances` the same client is borrowed a second time for another
account. With Alice funded and Bob empty, a read for Alice and Bob returns
`(500, 0)`. After a transfer of 170 units to Bob, reading Bob first returns
`(170, 330)`. Both balance reads are external calls without local writes
or new authorization. `lookup` separately calls balance and allowance
directly. The [caller rules](tests/parity/tokens/contract.rt)
pin the target, arguments and replies. A named shared parameter may also
borrow a temporary service or client. The compiler evaluates its target
once in argument order. Keep the handle inside the invocation. Passing
a mutable service, returning a handle and exporting a handle parameter
are unsupported.

Private helpers can also take ownership. For example,
`fn inspect(root: Storage, key: u32) -> u32` can read
`root.instance().get(&key).unwrap_or(0)`. Call `inspect(root.clone(), key)`
to keep using a cloneable storage handle. Both handles read the same
ledger. A helper taking `mut client: Reader<'_>` can change its own
`client.address` between calls. A shared `&Reader<'_>` cannot retarget
the client. The [warehouse guest](tests/host/tests/values/wire/owned_handles.rs)
reads the same key on two separate contracts using one client.

Place specifications on the caller of a helper that takes a mutable
reference, a service, a client or a trusted digest. These helpers expand in the caller. Keep
the call graph acyclic. A helper marked
`#[view]` may compute values and read storage inside a rule. It cannot write,
emit an event, call another contract or draw random values. Bind SDK
handles to immutable locals, for example `let storage = env.storage().persistent()`.

A constructor can return `()` or `Result<(), E>` with a contract error
type. Only successful creation installs the instance. The
[metadata example](tests/parity/token_tools/contract.rt) creates a token
description with six decimal places. Changing the constructor signature
requires updating deployment arguments.

### Resource objectives

Keep ordinary SDK calls such as `store.get::<_, Grant>(&key)`,
`store.extend_ttl(&key, threshold, duration)` and `event.publish(&env)`.
Choose an objective on the [build command](README.md#choose-a-resource-objective).
Neither objective changes the storage format, lifetime policy or public
interface. The [example token](../examples/sep41/token.rt) exercises both.

* The default CPU plan can reuse an immutable tagged key or an encoded
  record within a single Soroban frame. It compares both full input words.
  When the data fields of an event match a two-field record in name, type
  and order, the same map can serve the write and event. On a warm page,
  several key families can share an indexed table of constructed vectors.
  Both words must match. Entries hold keys, never the balances stored at
  those keys. A read after a debit therefore sees the debit even in a
  self-transfer. A successful TTL extension can establish presence for
  an immediately following read of the same key. The extension, actual
  read and decoder still execute.
* For a closed group of getters the memory plan can retain a checked host
  map. It validates the full symbol key set and every required member,
  including fields the getter discards. A missing required field hits
  the same guest trap as the bulk decoder, before calling `map_get`.
  Only small, flat records of up to
  four required fields with immediate symbol keys qualify. Records with a
  materialized fallback keep their ordinary private layout. The compiler
  follows calls from each export and initializes the first page only for
  entry points that can need it. The token's `balance`, `decimals`, `name`
  and `symbol` avoid that allocation for ordinary values. A transfer can
  take different paths for an ordinary address and a muxed address.
  Large boxed amounts, optional event fields or a bulk write can still
  require a page. The compiler checks the methods reached through private
  calls as well as the export itself.
* With the memory objective, a short vector can use a sequence of pushes
  before the first page exists. A bulk constructor remains available
  after initialization in mixed modules. The extra import has a cost on
  every invocation. User loops and observable object handles restrict
  this choice. Direct `host::` vector and byte calls retain the host
  representation, including tuples supplied as vectors. They keep
  the original bounds failures and check the declared return type.
* In a module with infrequent SDK vector edits, `set` and `push_back`
  can share an insertion import. Replacement deletes the indexed item
  before inserting at the same position. The delete checks the original
  bounds. An append inserts at the current length. Replacement copies
  an extra vector, so the compiler excludes repeated paths such as loop
  bodies. A large one-off edit can cost more. Check the individual edit
  and the total workload when choosing a build.
* For closed arithmetic methods with tuple scratch space and at least
  four distinct integer accessors, the memory plan can share two XDR
  imports for boxed reads. Ordinary immediate values skip the reader.
  The [numeric tests](tests/internal/numeric_reads.rs) check signed
  limits, cache eviction and tuple storage.
* When six otherwise separate imports can share four XDR byte operations,
  the backend can encode large signed amounts, muxed addresses and literal
  strings through the protocol's `ScVal` representation. Small signed
  amounts use checked tagged operations. A result outside the immediate
  range goes through full-width arithmetic. A checked comparison with
  `i128::MAX - amount` preserves the subtraction trap for negative amounts.
  Muxed account and contract addresses retain the full unsigned ID.
* The compiler can evaluate small signed and unsigned 256-bit operations
  on tagged words. Large operands and results retain the SDK operation
  unless a more specific range check applies. For example,
  [royalties](../examples/collectible/collectible.rt) can use a 160-bit
  intermediate for a signed 128-bit amount times an unsigned 32-bit rate
  divided by a positive literal. Narrowing still checks the final range.
  For a [bounded signed product](src/soroban/backend/bounded_product.rs)
  both factors must have magnitude at most 2^127 at every eligible site.
  The complete product fits in four 64-bit limbs, including both signs.
* Declared literal contract errors with unambiguous success types can
  propagate through private calls in a return word. The protocol-30 host
  escalates the contract error and rolls back the frame. A raw Wasm runner
  can see that word in place of an immediate failure. Compare
  public results, `try_call` errors and effects when testing compatibility.
  Internal diagnostics and the number of temporary objects may differ.

### Storage keys

Choose a domain and define the key’s wire representation before storing data.
Give an explicit type when necessary. For example,
`s.set::<u32, _>(&1, &n)` followed by `s.get::<u32, i128>(&1)` reads
`Some(n)` for `n: i128`. A signed key `1i32` is a different entry.
Explicit keys also work with `has`, `remove`, `update`, `try_update`
and entry lifetime methods.

A getter can infer its value type from a return type, a local annotation
or a fallback. For example, the [directory](tests/host/tests/values/inferred_get/guest.rs)
uses `expect("missing owner")` to require an address. Its list lookup
counts misses and returns an empty vector only when no list exists.
A stored empty list is a hit. A malformed list handle traps before
the fallback runs.

```rust
pub fn ids(e: Env, key: u32) -> Vec<u32> {
    let entries = e.storage().persistent();
    entries.get(&key).unwrap_or_else(|| Vec::new(&e))
}
```

`unwrap_or(value)` evaluates the value on a hit as well as a miss.
`unwrap_or_else` and `unwrap_or_default` compute the fallback only on
a miss. All three finish the lookup and validate a hit first. The
[allocation order example](tests/host/tests/values/wire/storage_order.rs)
compares the positions of new object handles within a single Wasm call.
Use XDR or typed values for comparisons between calls.

The example's `captures` method reads an array initializer with two
side effects and reuses the same bytes three times. Each constructor
creates a fresh SDK object. A private helper that only forwards a byte
slice preserves the evaluation of its other arguments, even if it never
reads them. This check covers immutable local arrays of at most 256
scalar values, with directly recognized copy sites. More complex helpers
and mutable or escaping slices can use internal host objects. Avoid
depending on specific handle numbers in application logic.

Renaming a Rust constant preserves stored data when its symbol stays the same.
Changing a symbol into a unit enum variant changes the ledger key.

| Source key | Stored key | When to use it |
| --- | --- | --- |
| `const COUNT: Symbol = symbol_short!("count");` | A bare symbol `count` | Preserve an existing singleton, as in the [counter](../examples/verified-counter/counter.rt). |
| `DataKey::Count` | A vector containing the symbol `Count` | Use an enum variant for a new singleton. |
| `DataKey::Balance(who)` | The tag and the address | Store a separate entry for each holder. |
| `DataKey::Pair(who, index)` | The tag, address and index | Use two payload fields. |
| `DataKey::Pair((who, index))` | The tag and a nested address/index tuple | Preserve an existing compound table key. The [vault](../examples/vault/vault.rt) uses this shape for allowances. |

Choose keys by their SDK encoding. An immutable local can hold a key.
The [records example](tests/parity/records/lib.rs) reserves a number
under an enum variant and retrieves it through a tuple.

```rust
let s = e.storage().persistent();
let key = Operation::Submitted(receipt.clone());
s.set(&key, &31u32);
let n: u32 = s.get(&(symbol_short!("Submitted"), receipt)).unwrap();
```

Both spellings encode the same vector, so `n` is 31. A `Vec<Val>` with
the same two entries also finds it. The [Rattle clauses](tests/parity/records/contract.rt)
name the enum in `modifies` and the tuple in `reads`. The SDK encodes a
named-field record as a map. The map must include the same fields, including
an explicit `Void` for an absent optional field. A raw map with that field
omitted is a different key. These operations do not require a signer by
themselves. An application must specify its own authorization policy.

A Rust byte array, a byte slice, `BytesN<N>` and `Bytes` with identical
contents refer to one key. An `&str` uses the SDK `String` tag, separate from
bytes and `Symbol`. The label example writes 89 and 7 using `"Code"`
and the four bytes `b"Code"`, then reads back both values.
The same conversions apply to nested tuple keys. For example, type
`let key = ("Code", (&bytes[..], 1u32));` and read it with
`s.get::<(&str, (&[u8], u32)), u32>(&key)`. The
[composite update](tests/parity/state/contract.rt) uses Rust text and
an array in one key. Reading it with an SDK `String` and `Bytes` finds
the same entry. On an empty ledger `composite(true)` returns
`(true, 1, 2)`. A subsequent `composite(false)` leaves the value at 1.
The last component counts one key evaluation and one callback invocation.

You can store a borrowed `&str` or `&[u8]` using `set`. The ledger holds
an SDK `String` or `Bytes`, respectively. Read and update through those
owned types. The borrowed types stay local to the contract.
The [storage example](tests/host/tests/values/borrowed_store/guest.rs)
also writes a tuple with both kinds of field.

```rust
let p = e.storage().persistent();
let title = "é";
let data = [0u8, 195, 169, 255];
let fragment = &data[1..3];
p.set::<_, &str>(&1u32, &title);
p.set(&2u32, &fragment);
let text: String = p.get(&1u32).unwrap();
let bytes: Bytes = p.get(&2u32).unwrap();
```

These two values have identical UTF-8 bytes and distinct ledger tags.
Reading the first as `Bytes` traps. The [host checks](tests/host/tests/values/borrowed_store.rs)
compare the encoded entries and check rollback on a wrong tag or
out-of-bounds slice.

For an optional borrowed input, read back an optional SDK value. In
[`stage`](tests/host/tests/values/borrowed_store/guest.rs) the outer
`Option` in `get::<_, Option<Bytes>>` records whether the key exists.
The inner one distinguishes a stored `Void` from a byte object.

```rust
let t = e.storage().temporary();
t.remove(&2u32);
assert!(t.get::<_, Option<Bytes>>(&2u32).is_none());
t.set::<_, Option<&[u8]>>(&2u32, &None);
assert!(t.get::<_, Option<Bytes>>(&2u32).unwrap().is_none());
let empty: &[u8] = b"";
t.set(&2u32, &Some(empty));
assert!(t.get::<_, Option<Bytes>>(&2u32).unwrap().unwrap().is_empty());
```

The same distinction holds for `Option<&str>` and `Option<String>`.
Use owned SDK payloads in `get`, `update` and `try_update`. An SDK
read cannot return a reference into the guest that wrote the entry.

A byte array can also be the stored value. In the
[record update example](tests/host/tests/values/byte_store/guest.rs),
`p.get::<_, [u8; 4]>(&key)` reads a four-byte value previously stored
as `BytesN<4>` or an array. `advance` increments its second byte,
starting with zeros on a miss. In `revise`, the callback writes an
instance marker before choosing `Ok` or `Err`. A handled `Err` leaves
the marker and skips the persistent update. A typed read of a value
of the wrong width traps even if the caller only needs `is_some()`.
That trap also rolls back earlier writes in the invocation.

Tuple fields retain their individual widths. In
[`packet`](tests/host/tests/values/borrowed_store/guest.rs),
`([u8; 4], u32)` uses the same ledger representation as
`(BytesN<4>, u32)`. A successful `try_update` increments one byte and
the revision together. The [replacement checks](tests/host/tests/values/borrowed_store.rs)
reject missing fields, a wrong byte count and an `i32` revision even
when the contract only asks whether the result is `Some`. Use
`BytesN<4>` in public signatures.

In the [byte store](tests/host/tests/values/byte_store/guest.rs),
`optional` looks up `Option<[u8; 4]>` in temporary storage.
The outer `Option` records whether the key exists. Before
any write the result is 0. `stage(None)` creates a stored `Void` and
`optional` returns 1. One call to `cycle` replaces that sentinel with
`[5, 6, 7, 8]`, so `optional` now returns 7.

A [dynamic symbol](tests/parity/state/contract.rt) can overwrite a literal.
A `Val` can also overwrite a typed key. In `replace`, calling with key
`41u32`, its `Val` and `93` returns 93. A `Val` holding `41i32` gives 1.
The compiler groups possible aliases within each storage domain. An
unrestricted vector or tuple can alias a tagged key. Map and named-field
keys can also agree. A proof may conservatively fail when two encodings
cannot be distinguished. Use `storage.get::<_, Address>(&ADMIN)` when
inference is ambiguous. Check existing encodings before changing a
deployed key.
When an entry might alias a dynamic key, use its full domain and key in
Rattle clauses, such as `instance[symbol_short!("A")]`. A bare `A` would
be ambiguous even if the write occurs through a generic helper.

#### Private record views

In the [SEP-41 token](../examples/sep41/token.rt), the ledger key remains
a vector containing the symbol `Allowance` and a map with `owner` and
`spender` fields.
The compiler can keep just the payload of a known single-field variant
until the storage call builds that vector. The stored value remains a map
with `amount` and `live_until_ledger`. No data migration or ABI change is
required.

For a flat record with required boolean, address or 32-, 64- or 128-bit
integer fields, the [compiler](src/soroban/backend/linear/records.rs) can
unpack a hit into private Wasm memory and read the fields there. It checks
every field before applying the expiry rule, even when the caller reads
only one. The loaded record, eager default and expired value each get a
separate memory slot. The compiler keeps the ordinary representation when
a record escapes, a call could overwrite a live view, or connected code
can observe raw handles.

Keep the compiler build that emitted the verified Wasm. [Replay](src/soroban/backend/lift.rs)
requires an exact match with the compiler's canonical output, even when
two builds use identical ledger encodings. The [independent proof](tests/compiler_proofs/record_views.rs)
checks a two-field loader. The [opt-in host comparison](tests/host/tests/sep41.rs)
checks both token Wasms with swapped owner and spender, missing keys,
large amounts, logical expiry before TTL expiry, extra fields and malformed records.
For malformed entries it compares the public error and rollback. The host
can mask distinct internal traps as `Context/InvalidAction`.

#### Read a stored value as a different type

Each SDK `set` serializes the supplied value independently. Each `get`
checks the current entry using that read's type. The
[compatibility guest](tests/parity/compat/lib.rs) reads a number as a
`Val` before converting it back to `u32`.

```rust
let s = e.storage().temporary();
s.set(&k, &n);
let raw = s.get::<_, Val>(&k).unwrap();
u32::try_from_val(&e, &raw).unwrap()
```

With symbol key `Price`, `read_word(Price, 7)` stores and returns `7u32`.
`bump_word(Price, u32::MAX)` starts with a raw word, applies a typed update
and stores zero. `retype(Price, 7, true)` replaces the number with a boolean
before reading it as a number. That call traps and both writes roll back.
A fallback applies only to a missing key. `present_word(Price)` removes
the entry and stores `Void`. It returns `(true, true, true)` because the
second lookup produced `Some(Void)` locally. The
[annotated source](tests/parity/compat/contract.rt) checks these outcomes.
Run `SDK_TOOLCHAIN=1.96.0 make test-parity` to compare the guests.

These local test methods overwrite caller-selected keys without requiring
authorization. A newer writer can break older readers by changing the
stored tag. A literal such as `&5` can infer `i32` even if another method
reads a `u32`. Use `&5u32` or `set::<_, u32>` when that is the intended
type. Earlier compiler builds rejected some mixed uses at compilation.
The SDK's executable references still require 32-byte hashes.

| Domain | Use | Lifetime |
| --- | --- | --- |
| `env.storage().instance()` | Small shared settings such as an administrator | Tied to the contract instance |
| `env.storage().persistent()` | Durable records such as balances | Each key has an independent lifetime and can be restored |
| `env.storage().temporary()` | Short-lived records such as a nonce | Expired entries cannot be restored |

### Read, update and expire entries

- `storage.get(&key)` returns `Option<T>`. Use `has` to test presence, `unwrap_or` to supply a default or `unwrap` to require an existing entry.
- `storage.set(&key, &value)` stores a value. `storage.remove(&key)` requests a deletion even when the entry is absent. Include the key in `modifies` and account for write access during simulation.
- `storage.update(&key, |v: Option<u32>| v.unwrap_or(0) + 1)` reads the key once, stores the callback’s result and returns it.
- `try_update` accepts a callback returning `Result<T, E>`. An `Err` skips the final write. If the caller handles the error, other writes made inside the callback remain. A `return` or `?` inside a closure ends that callback. The enclosing method resumes with the update's result.
- `storage.extend_ttl(&key, threshold, extend_to)` extends a persistent or temporary entry. On instance storage, omit the key. Instance and persistent storage also support `extend_ttl_with_limits`. `env.storage().max_ttl()` returns the maximum remaining lifetime in ledgers.

Both updates evaluate the key once and call the callback once with
`Option<T>` by value. Pass a function such as
`s.instance().update(&KEY, next_score)`, an inline closure or a closure
bound to a local. A function item takes only the previous value. To
use the environment or other local state, capture it in a closure.

The [scores example](tests/parity/state/contract.rt) passes `&mut add` to
the persistent update, then moves `add` into the temporary update. Both
use the same counter. On an empty ledger, `advance(2)` returns
`(1, 3, 4, 2)`. On a fresh ledger, `guarded(false)` catches the error,
leaving the temporary key absent and the callback's instance write intact.
The `marker` example passes a private function an `Option<Val>`.
`marker(true)` preserves a stored `Void` as `Some`, while `marker(false)`
removes the key first and stores the default `7u32` for `None`.
The [paired tests](tests/parity/tests/state.rs) also check rollback when
a later update traps.

`s.try_update::<_, u32, _>(&key, callback)` can infer the error from
a named callback, a typed result or a returned `Err(PriceError::Expired)`.
Give the error type explicitly if the callback only returns `Ok`.
With `s.update::<_, Option<Val>>`, the callback receives `None` for a
missing key, `Some(None)` for stored `Void` and `Some(Some(v))` for
a non-void payload. A returned `Some(Val::VOID.to_val())` is locally
present. It serializes as `Void` and the next typed read sees `Some(None)`.
Compare `flagged(0)` and `flagged(1)` in the [state tests](tests/parity/tests/state.rs).
Only the first starts with a missing entry.

The [storage fixture](tests/fixtures/sdk_storage.rt) and its
[host tests](tests/host/tests/sdk/) exercise the different key encodings,
update callbacks and TTL operations. Ledger TTL and an application's own
expiry checks are independent.

The [Stellar TTL example](tests/parity/tests/stellar/ttl.rs) starts with
5,000 ledgers of persistent storage. With 1,001 left the call leaves
it alone. With 1,000 left it refreshes the entry to 5,000. Simulating
one ledger past expiry places the archived key in the restore list.
A temporary key one ledger past expiry is gone. Extending it fails, so
decide whether the caller should create a fresh entry or return an error.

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
Both accept a local contract error or an SDK `Error` expression too.
The SDK evaluates the error expression only when the assertion fails.

```rust
assert_with_error!(&e, ok, Error::from_contract_error(code + 1));
```

Run `SDK_TOOLCHAIN=1.96.0 make test-parity` and see
[`extensions.demand`](tests/parity/extensions/lib.rs). Passing
`(true, u32::MAX)` returns `u32::MAX`. Passing `(false, 98)` rejects
with contract code 99. `reject(false, u32::MAX)` forwards the full code
through `panic_with_error!`. Failure rolls back writes in the invocation.
An enum used in a typed guard is retained in the contract specification.
An error handled only inside a local `Result` needs no extra declaration
in a caller's bindings unless it also reaches the published interface.

The [presence contract](tests/parity/presence/contract.rt) distinguishes
a missing entry from a value whose wire tag is `Void`. With one `Void`
in `Vec<Val>`, `inspect(items, 0)` returns `(true, true, true)` and
`inspect(items, 1)` returns three false flags. For a map of optional
prices, `lookup` returns a status and an amount. Status 0 means missing,
1 means stored `None`, 2 carries the price and 3 means conversion failed.
`ledger(true)` stores `Void` at instance key `7u32` and returns two
true flags. `ledger(false)` removes it and returns two false flags.
The presence flag is local. Existing keys and payloads keep their
wire encoding.

For the SDK form, a local `Some(Val::VOID.to_val())` is present. A local
`Ok(error.to_val())` is successful, even if `error` is an SDK `Error`.
The SDK sends one word when it encodes either value. A caller receives
`None` for the first word. For the second, returning it from the contract
causes the host to reject the call with that error and roll back its effects.
The earlier free-function Rattle shorthand guards against both ambiguous
success values.

Run `SDK_TOOLCHAIN=1.96.0 make test-parity` to compare the SDK and the
[presence guest](tests/parity/presence/lib.rs). The `snapshot` example
stores a record at the instance key `CELL`, overwriting its previous value.
Passing `Void` and owner `1` gives `(true, true, true, 1)`. The three
flags report a locally present field, an encoded `Void` and an absent
field after reading the stored record. Passing `0u32` gives
`(true, false, false, 1)` for the same owner. Neither call needs a signer.
For `outcome(9, true)` the host returns contract error 9. The local
`local` method can still inspect the original Rust variant.
In `quote(Void, true)` the local type is `Result<Option<Val>, QuoteError>`.
The result is `(true, 0, 0)`. The first flag records a local `Ok(Some(_))`
before the round trip. The encoded word decodes to `Ok(None)`.
A contract error with the declared code 3 instead gives `(true, 2, 3)`.
An undeclared contract code 99 gives `(true, 3, 99)`. The error category
matters too. See the [paired tests](tests/parity/tests/presence.rs).
These conversions are local. They do not add a public spec type for a
nested option whose tags collide.

`carried` checks local payloads in tuple structs and enum variants.
`accept` stores a serialized envelope at persistent key `5u32`. It
returns false if the encoded reply cannot convert to the named error.
`forward` writes the amount to temporary storage and reads it back using
the same key passed through `Ok(raw)`. A returned object may have a
different handle while identifying the same ledger key.

The same rule applies to a private helper returning a named record.
In the presence example, `handoff(Void, Error(Contract, 7))` reports
`(true, true)` for locally constructed `Some` and `Ok`. Calling
`fallback(false, true)` removes the instance key `NOTE` and reads a
local default with `None` and `Err`. It also returns `(true, true)`,
this time for `is_none` and `is_err`. With `save = true` the stored
numbers take precedence and both flags are false. `refresh()` overwrites
`NOTE`, tests the original result of `update` and reads the same key
back. All four flags are true. The first two observe the original
variants and the final two observe their single-word encodings.

The [collection example](tests/host/tests/values/wire/guest.rs) keeps
`Some(raw)` in a Rust tuple and a fixed array, then constructs an SDK
vector. For `raw = Void` the local value is present even after the private
helper returns. Reading the first SDK element gives `None`.

```rust
let items: [Option<Val>; 2] = [Some(raw), None];
let present = items[0].is_some();
let saved = Vec::from_array(&env, items);
let absent = saved.get_unchecked(0).is_none();
```

The pair `(present, absent)` is `(true, true)` for `Void` and
`(true, false)` for a number. This conversion happens for an inferred
`vec!`, `map!`, `Vec::from_iter` and `extend` too. A map uses the
serialized key. In `map![&env, (Some(raw), 3u32), (None, 4u32)]` with
`raw = Void` the last insertion replaces the first. A tuple in
instance storage uses the same encoding as its `IntoVal` conversion.
Only the stored copy changes representation. The call can still inspect
the original Rust tuple.

A direct call such as `Self::seen(item)` also receives the original Rust
value, even when `seen` is public. A callback receives the item its
iterator or lookup supplies. Try the [callback example](tests/host/tests/values/wire/returns.rs)
with `raw = Val::from_void().to_val()` and `seen(item) = item.is_some()`.

```rust
let row: Vec<Option<Val>> = vec![&e, Some(raw)];
let hit = row.get(0).is_some_and(Self::seen);
let miss = row.get(1).is_some_and(Self::seen);
let local = [Some(raw)].map(Self::seen);
(hit, miss, local[0])
```

The result is `(false, false, true)`. The first lookup finds a stored
`Void` and calls `seen(None)`. The missing second slot skips the callback.
The Rust array still contains `Some(raw)`. With a number, the result is
`(true, false, true)`. The same distinction applies inside a tuple,
a contract record, `Option<Result<Val, E>>` and `Result<Option<Val>, E>`.
A typed read of a declared error checks both its category and code.

The [return example](tests/host/tests/values/wire/returns.rs) writes
an instance key before returning `Ok(Some(raw))`. A direct call can
inspect that `Ok`, continue and commit the update. When the exported
entry point returns an error word, the host sees a failed invocation and
rolls back the update. Its numeric code survives even when the declared
error enum omits it. A typed client can fail to decode that code. No
additional field or tag is written to the ledger. Existing serialized
values cannot recover a private Rust variant that shared their encoding.

If callers need to distinguish `Some(Void)` from `None`, return a
presence flag and a value, or use a tagged contract enum. The compiler rejects ambiguous SDK specifications
even through nested containers. For example, `Option<Result<(), E>>`
can encode `Void` two ways and `Result<Option<Error>, E>` can encode
an error on both paths. A `#[contracttype]` struct needs at least one
field. The contract marker and no-data events can still be empty.

For a local result, `u32::from_str_radix("3f", 16).ok()` returns
`Some(63)` and `.err()` returns `None`. When a fresh result holds an
immediate scalar, the compiler can take that projection directly.
The payload is evaluated once even on the absent arm, so
`Result::<u32, u32>::Err(7 / n).ok()` still traps for zero. The
shortcut has no effect on storage, contract errors or the public ABI.
Dynamically selected variants and object payloads can require a private
container.

Use `?` to return early from a function. An `Option` returns `None` when
the value is absent. A `Result` can return the original error even when
the success types differ. A function returning `Result<T, Error>` can
also propagate an SDK `ConversionError`, a contract error, `ScError` or
`xdr::Error`. The SDK maps depth and length limit failures to
`Context/ExceededLimit` and other guest codec errors to
`Value/InvalidInput`. In a tuple the same mapping applies to the first
failed field. See [validate_word](tests/host/tests/values/wire/private_inputs.rs).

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
records or enums with `#[derive(Default)]`. A record can derive defaults for
primitive integers, booleans, unit, `Val` and optional fields. A required
`Address` has no default. Nested local and generic records can include
tuples, boxed fields with defaults and fixed arrays of up to 32 items.
The compiler rejects recursive or oversized defaults at depth 64 or
above 16,384 expanded values. A default supplies an in-memory fallback.
Use `set` to persist it.

For an SDK `#[contracttype]` or `#[contracterror]` enum, mark exactly one
unit variant with `#[default]`. A numbered variant keeps its declared
code. A tagged variant keeps its symbol, even if another variant appears
first. The [warehouse guest](tests/host/tests/values/wire/owned_handles.rs)
reads `Open` for an absent key and keeps an existing `Pending` amount.

```rust
#[contracttype]
#[derive(Clone, Default)]
pub enum Stage {
    Pending(u32),
    #[default]
    Open,
}

fn current_stage(e: &Env) -> Stage {
    e.storage().instance().get::<_, Stage>(&symbol_short!("stage")).unwrap_or_default()
}
```

Use `match` or `matches!` to check a case. A nested arm such as
`Ok(Ok(value))` examines the payload only after both successful
discriminants match. [Patterns and guards](#patterns-and-guards) cover named cases,
literals, ranges and nested payloads. Include the missing cases or a
final `_`. A guarded case alone cannot establish exhaustiveness.
When consecutive unguarded arms cover the two cases of an owned option
or result, the compiler can read the outer discriminant once. The
[dispatch cases](tests/typed/dispatch.rs) show why each nested payload
read still runs in its original arm. A fresh SDK object handle can have
a different numeric value even when it refers to the same object.

Where you handle the error determines which writes survive.

- Inside the contract, a caller can `match` a helper's `Err` and continue. Returning from a helper does not undo its writes.
- At the contract boundary, returning an error rolls back the invocation. An `Ok` returns the underlying value. An `Option` returning `None` still counts as a successful invocation.
- Across contracts, a normal client call propagates failure. Use a `try_` method to inspect the failure or provide a fallback. A failed callee's writes stay rolled back even if the caller continues.

See the [quote service](tests/fixtures/fallible.rt), its [client](tests/fixtures/fallible_client.rt) and the [rollback tests](tests/host/tests/fallible.rs). In a specification, use `is_ok`, `is_err`, `is_some` or `is_none` to establish which case holds before calling `unwrap` or `unwrap_err`.

### Callbacks on values

Use the ordinary Rust spelling to price an optional allowance.

```rust
limit.filter(|&max| max >= used)
     .and_then(|max| max.checked_sub(used))
     .map(|left| left.min(100))
```

For `Some(20u32)` and `used = 8` this yields `Some(12)`. If `used` is
21 the filter returns `None`. [Choices](tests/parity/choices/contract.rt)
includes a complete contract and [host comparisons](tests/parity/tests/choices.rs).

| Receiver | Operations |
| --- | --- |
| `bool` | `then`, `then_some` |
| `Option` and `Result` | `map`, `map_or`, `map_or_else`, `and`, `and_then`, `or`, `or_else`, `inspect`, `expect`, `unwrap_or_else` |
| `Option` | `filter`, `is_some_and`, `is_none_or`, `ok_or`, `ok_or_else`, `xor`, `zip`, `unzip` |
| `Result` | `map_err`, `inspect_err`, `is_ok_and`, `is_err_and`, `ok`, `err`, `expect_err` |

Ordinary arguments run eagerly. `then_some(n + 1)` can overflow even
when the receiver is false. `then(|| n + 1)` runs only on the true path.
The same distinction applies to `unwrap_or` and `unwrap_or_else`. An
`expect` message must be a string literal. A failed expectation traps.

Use a synchronous closure or a local function without an `Env`
parameter. A closure can capture an environment and update mutable
locals. A `move` closure has its own copies of mutable captures. Predicate
inputs that borrow a value accept `|v| *v > 0` or `|&v| v > 0`.
A `return` or `?` ends the current callback. Give the callback a return
type if inference cannot resolve an early exit. A callback cannot jump to
an enclosing loop. These forms inline the body and do not create a
first-class closure object. The same wire-type limits apply to returned
options and results. Conversion errors from SDK collections use the
separate local result representation.

Bind a closure locally to use its captured state more than once. For
example, the [directory guest](tests/parity/directory/contract.rt) passes
`&mut offset` to `Option::map` and calls `offset` again. For
`deltas(1, -1)` the first positive amount is scaled by 997 and the second
by 1000. The two offsets are 1 and 2. Expect `(998, -998, 0)`. The last
component is the unchanged outer counter.

`let scale = 997` picks up the `i128` width from multiplication with the
typed amount. Inference can also use a later call or return type for a
local integer literal or a branch of literals. Annotate ambiguous or
conflicting inputs. A bound closure keeps one signature, sees bindings
from its declaration and may take a single typed mutable argument last.
A `move` capture cannot copy a mutable reference. The method allows up
to 256 combined expansions of named closures and borrowed helpers.
Keep closures local. They have no contract or storage encoding.

Pass a callback to a private helper with a concrete function signature.
The [fee example](tests/parity/transforms/lib.rs) accepts a generic
`F: FnMut(T) -> T` in a `where` clause. Its `spend(17, 3)` calls the
same closure twice and returns 10 after charging 3 and 4. An `Fn` rule
can borrow its input. An `impl FnOnce(T) -> T` parameter can be called
once outside a loop. Passing a copyable `move` closure by value snapshots
its environment, while passing `&mut` shares subsequent updates. These
are statically resolved calls inside the guest. There is no callback
object in storage or in the SDK interface.

On booleans, `&`, `|` and `^` always evaluate both operands. The compound
assignments also evaluate the right-hand side once. [Choices](tests/parity/choices/lib.rs)
returns `(false, true, true, 3)` from `policy(false, true)`. Use `&&`
and `||` when the second check should be skipped.

### Local borrows and nested results

Take a pending amount only if the adjusted amount fits the limit.

```rust
let mut pending = Some(10u32);
let taken = pending.take_if(|n| {
    *n = n.saturating_add(1);
    *n <= limit
});
```

For `limit = 10`, `taken` is `None` and `pending` is `Some(11)`. For
`limit = 11`, `taken` is `Some(11)` and `pending` is `None`. The
[pair](tests/parity/outcomes/contract.rt) and
[host tests](tests/parity/tests/outcomes.rs) include absence, saturation,
early exits and changes made through an error binding.

* `replace` and `take` return the previous option. `insert` and
  `get_or_insert` evaluate their argument eagerly. `get_or_insert_with`
  calls the closure only for an empty slot. `get_or_insert_default`
  uses the item type's default. Assign through the returned reference
  with `*entry = value`.
* Borrow a local with `let p = &mut value`. A field, array element or
  active `Option` or `Result` payload can also be the target.
  `if let Some(n) = pending.as_mut() { *n += 1; }` edits the owner.
  The same applies to a mutable match arm and a `let ... else` binding.
  `core::mem::take`, `replace` and `swap` act on local bindings.
  An exclusive borrow reserves its owner through the last statement
  that refers to the binding. Avoid overlapping borrows and separate
  mutable alternatives into distinct arms.
* A named `Option` or `Result` can hold a pending local mutable view.
  For example, `let halves = row.split_at_mut_checked(cut);` followed by
  `if let Some((l, r)) = halves { l[0] = 3; r[0] = 4; }` changes both
  halves when the cut is valid and neither when it is out of bounds.
  The [span example](tests/parity/spans/lib.rs) starts with `[5, 8]`.
  It returns 34 for a cut at 1 and 58 for a cut at 3. A cut at 0 or 2
  would leave one side empty and trap on the indexed write. Check for
  that case if a caller chooses the cut. Consume the view once, before
  reusing its owner. It cannot escape into another call or ledger value.
* `as_ref` and `as_mut` support immediate patterns, extraction and
  callbacks. Use `copied` or `cloned` on a shared view. `as_deref`
  and `as_deref_mut` recognize a matching reference view. The pinned
  option accessors accept `core::pin::Pin::new` on movable locals.
  `as_slice` and `as_mut_slice` on an option have zero or one element.
  `iter` and `iter_mut` skip the absent or error case. Consume mutable
  items in a loop or callback before continuing the traversal. A
  short-circuiting callback keeps the preceding writes, including
  those to the last item it visited.
* `None::<u32>`, `Option::<u32>::Some(1)` and `Ok::<u32, bool>(3)`
  supply explicit types. Locals can hold `Some(())`, `Some(None)` or
  `Err(5u32)`. When wire tags would overlap the compiler keeps an
  independent discriminant. `flatten` removes one matching layer.
  `transpose` exchanges an option and a result without losing the error.
  For example, `Some(Err(5))` becomes `Err(5)` while `None` becomes
  `Ok(None)`.
* A pure rule can use `x.is_some_and(|v| v > 0)` or
  `result == x.map(|n| n.saturating_add(1))`. Its compiler-generated
  temporaries are private to that evaluation. Do not assign to an
  input or declare a local in a rule.

These operations edit local copies. A value read from storage still
requires an explicit write to persist. Local references, ordinary
Rust errors and ambiguous nested variants cannot appear in storage
or the public ABI. Return a representable value or map a failure
to a contract error. This subset does not infer arbitrary lifetimes,
support custom `Deref` implementations or expose guest pointers.
See the [Rust method inventory](tests/parity/#rust-core-methods).

### Integer constants

Constants may refer to other integer constants. For example,
`const DAY: u32 = 17_280;`, `const EXTEND: u32 = 7 * DAY;` and
`const AT: u32 = EXTEND - DAY;` give a threshold of `103_680` ledgers.
The [constant tests](tests/typed/helpers.rs) cover signed division and
remainder, bit operations, shifts and narrow casts. A closed primitive
`saturating_add`, `saturating_sub` or `saturating_mul` clamps at its own
width. For example, `const LIMIT: u32 = 1u32.saturating_sub(5);` has
value zero. The [integer tests](tests/typed/numbers.rs) also cover
`abs_diff`, `midpoint`, powers, rotations, bit counts, bit reversal,
byte swapping and wrapping operations in constants. For example,
`1u128.rotate_right(64)`
can define a mask. Each ordinary arithmetic step must fit its own type.
An ordinary shift count must be smaller than the operand width.
A constant cannot read a mutable local or the host. Use literal sizes for
array types. Check existing keys before changing a constant used to
construct them. A changed TTL threshold applies at the next extension.

### Diagnostics in a release build

Use `soroban_sdk::panic_with_error!(&e, Error::from_contract_error(id))`
to raise a contract error. The older `soroban_sdk::panic_error!` alias
accepts those same two expressions. In the [legacy call](tests/parity/compat/contract.rt),
`legacy(29, true)` returns 29 and `legacy(29, false)` raises contract error
29. Neither path needs a signature or writes any data.

`assert!`, `assert_eq!` and `assert_ne!` are active checks. `panic!()` or
`panic!("message")` aborts. A literal message may contain positional or
named placeholders. `assert!(n <= 18, "invalid scale {}", n)` accepts 18
and traps for 19. Expressions in the message run once in source order
on the failing path. Release builds omit rendered text. Keep widths
fixed and use ordinary values. The direct compiler has no user-defined
formatting traits. Use a contract error when callers must distinguish
failure codes.

`log!` and `debug_assert!`, including its equality and inequality variants,
type-check their arguments but do not evaluate them in a release build.
A direct `env.logs().add("value", &[value])` evaluates its
arguments before omitting the log. Keep side effects and safety checks
out of debug macros. The [diagnostics pair](tests/parity/diagnostics/contract.rt)
and its [execution tests](tests/parity/tests/diagnostics.rs) show exactly
which writes survive. `Logs::add` and the deprecated `Logs::log` also
accept a named `&'static str` and a borrowed `&[Val]` window. On a fresh
contract `observe(7)` returns `(12, false)`. The message expression
runs before the slice bounds and the release `log!` skips a storage write.
It needs no authorization. Keep the format string in `log!` literal.

## Specifications

The [0.4.0 verification guide](verification.md) shows how to compose
typed token rules, name client replies, require specific errors, cover
boundary cases and check module-level invariants. These constructs exist
only in proof code. Use `--expand --explain` to inspect the resulting
conditions and their assumptions.

In [VS Code](../editor/#read-and-fold-conditions), place the cursor on a
clause for an inline explanation. Hover over its keyword for details.
**Rattle: Toggle Conditions Here** collapses just this section.
Run **Rattle: Verify Current Contract** for proofs.

Give every export at least one rule for a verified build. Rules describe
what the method must do. For instance, `requires_auth { owner }` requires
an actual `owner.require_auth()` call in the body.

In an `ensures` clause, `result` denotes the method's return value.
For example, `ensures { result == n }` still checks the final value
when the body of an SDK method contains `let result = n;`. The binding
is local to the body. Reserve `result` in rules and shorthand contracts.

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
| `calls { quote: token::balance(asset, owner) }` | Require this target, method and argument list. Use `response(quote)`, or `response(0)` for the first call. |
| `renews { Balance[id].extend_ttl(3, 6) }` | Permit and require this exact keyed extension request on success. |
| `ensures { live_until(Balance[id]) >= deadline }` | Check the absolute live ledger of a present entry. |
| `rejects { n < 0 => Error::Negative }` | Check the first contract error on a disjoint, feasible input region. |
| `cover { positive: n > 0 && result > 0 }` | Require a defined modeled success with these initial inputs and this result. |
| `cover { negative: n < 0 => Error::Negative }` | Require a concrete model of a refusal with that first error. |
| `apply { fungible::move_exact(Balance, from, to, n) }` | Import `rattle::proof::fungible` and apply the exact transfer law and key restrictions. |
| `emits { Paid(owner, amount) }` | Require this declared event and its field values, in declaration order. |
| `validates { env.crypto().ed25519_verify(&key, &payload, &sig) }` | Require a signature check with these arguments. |
| `authorizes { env.authorize_as_current_contract(entries) }` | Require this nested authorization request. |
| `uses { env.storage().instance().extend_ttl(15000, 25000) }` | Permit this host operation with these arguments. A bare host name allows any arguments for that operation. |

A getter can refresh the lifetime of a live record while leaving its value
alone. Write the exact `extend_ttl` or `extend_ttl_with_limits` call in
`modifies` to limit the permission to that key, storage class and set of
arguments. This permits a conditional refresh. It does not require the
refresh to run or prove when the host will archive an entry. To make the
request mandatory and check its effect on the deadline, use
[`renews` and `live_until`](verification.md#require-a-renewal). For instance
and code lifetimes, use `uses`. See [the storage pair](tests/parity/state/contract.rt)
and the [vault balance query](../examples/vault/vault.rt).

For a custom argument list, convert a tuple with
`owner.require_auth_for_args((first, second).into_val(&env))`. A named
tuple works as well. The [authorization tests](tests/parity/tests/access.rs)
exercise a matching signature and one with the amounts reversed.
In the [two-party swap](tests/parity/tests/stellar/assets/swap.rs) each
participant signs a separate invocation tree including their token
transfer. A wrong subcall leaves both balances unchanged. Resubmitting
the corrected pair succeeds once. A proof of the contract's authorization
requests still relies on the host for signature and nonce checks.
A `BytesN<N>` value can use `.into()` when the destination expects
`Bytes`, as in a signature payload.

The verifier checks order and count **within** each of `requires_auth`,
`calls`, `emits`, `validates` and `authorizes`. Omitting one of these clauses permits
no effects of that kind. Use guarded entries for conditional effects, such
as `emits { if enabled { Paid(owner, amount) } }`. An authorization or
signature check must precede writes, events and external calls.

Without `requires` the verifier checks successful executions and demands
at least one feasible success in its model. The model permits choices
for external replies and opaque host values. A witness does not promise
that a particular ledger, caller or network will allow the invocation,
or that the method succeeds for every input.

**Optional shorthand.** The [vault](../examples/vault/vault.rt) and
[RWA](../examples/rwa/rwa.rt) use unambiguous wire names in longer rules.
For instance, `Shares[owner]` refers to the value of
`persistent[DataKey::Shares(owner)]`. In this shorthand missing numbers
default to zero and booleans to false. Use `Shares.has(owner)` to check
presence. A bare table name in a frame permits every key in that table.
Use the explicit domain when multiple keys share a name.

### Prove a checked read from an SDK collection

Soroban validates the outer type of a `Vec<u32>` argument when the guest
receives it. Each entry has its own type tag. For a read that can recover
from a malformed value, the SDK form is `xs.try_get(0)`. It can return
`Ok(None)` for a missing item or `Err(_)` for a malformed one.

For `Vec<u32>`, bind `Err(marker)` to inspect a local `ConversionError`.
The marker carries no rejected word. Use `Error::from(marker)` to obtain
`Value/UnexpectedType`. The same conversion applies when `?` propagates
the marker to an SDK `Error`.

```rust
pub fn remember(e: Env, items: Vec<u32>, mark: u32) -> Result<u32, Error> {
    e.storage().instance().set(&5u32, &mark);
    let first = items.try_get(0)?;
    Ok(first.unwrap_or(17))
}
```

The [native SDK and Wasm test](tests/host/tests/values/wire.rs) calls
[this method](tests/host/tests/values/wire/recovery.rs) with a valid row,
a malformed row and an empty row. The empty row returns 17 and commits
the write. The malformed row returns an SDK error from the guest. At the
contract boundary the host turns a non-contract error into
`Context/InvalidAction` and rolls back the write. To expose a stable
contract code, explicitly map the failure to a `#[contracterror]` variant.

`Vec::try_iter` keeps the element's conversion error type. For example,
a `Vec<u64>` yields SDK `Error` on a wrong tag. `Map::try_iter` always
returns `ConversionError` on a bad key or value. The iterator advances
past either failure.

Use a Rattle precondition to specify when an infallible read must succeed.

```rust
pub fn first(xs: Vec<u32>) -> u32
    requires { !xs.is_empty() && xs.try_get(0).is_ok() }
{
    xs.get_unchecked(0)
}
```

For `[7, false]` this returns 7 without reading the second entry. For
`[false, 7]` the guest traps. Replacing `is_ok()` with `is_err()` leaves
no successful execution on that domain and fails verification. The proof
checks decoded entries at their actual indices and map keys. The
[page example](tests/parity/vectors/contract.rt) checks only its three
possible outer entries. It can reverse pages without reading the values
inside them. These reads do not modify storage or require a caller.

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
  per clause. A group can apply an imported built-in law. It cannot
  apply another user-defined group. Keep rules for a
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

Bind an event once with `let paid = Paid { owner, amount };`. Read
`paid.topics(&env)` and `paid.data(&env)` without publishing, then use
`paid.publish(&env)` or `env.events().publish_event(&paid)`. Each field
initializer runs once in source order. The event uses declaration order.
The explicit `Event::topics(&paid, &env)` form is also available.
Use `DefaultMap::publish(&event, &env)` or
`<DefaultMap as Event>::publish(&event, &env)` to select the concrete owner.
In the [event comparison](tests/parity/eventmaps/contract.rt),
`automatic` publishes once. Reading `<DefaultMap as Event>::data(&event, &env)`
returns the same payload without publishing a second event.
For a borrowed declaration use `<Fill<'_> as Event>::publish(&event, &env)`.
The type must own the borrowed event.

In the [swap example](tests/host/tests/values/wire/owned_handles.rs),
`Swap<'a, 'b>` has a `trade: (&'a Address, &'b Address, i128, Option<&'b u32>)`
field. Passing `(&buyer, &seller, amount, until.as_ref())` publishes
four values as a single tuple. With no expiry the fourth value is void.
Each initializer runs once. Lifetimes stay local, so callers see the
same specification and event values as for an owned tuple. The same
guest uses `Option<(&'a Address, u32, Option<&'a Val>)>` in a default map
event. An inactive offer omits the entire `details` key. An active offer
keeps `Some(&empty)` locally even when the value encodes as void.

Use tuple literals with up to 12 components per tuple. Mark shared
references with their declared lifetimes. Use `Some`, `None` or
`.as_ref()` for an optional borrow. The compiler checks each position
independently. A `'static` reference requires a promoted scalar or an
absent optional payload. Construct the tuple in the initializer so the
references are visible. A borrowed `Result` cannot supply a tuple element.

An explicit local type such as `let view: &Paid = &paid;` keeps the same
fields. Read `view.amount` directly without re-evaluating the initializer.
If a field itself holds a shared reference, dereference it as in
[`*view.units`](tests/host/tests/values/wire/owned_handles.rs). These
local annotations leave the event topics and payload unchanged.

The [warehouse's `tags` method](tests/host/tests/values/wire/owned_handles.rs)
uses `Option<Val>`, `Result<Val, Error>` and a borrowed record.
It also nests the two wrappers in both orders. The private values retain
their tags until each field is converted to a single event word. Field reads
still distinguish `Some(Void)` from `None` and `Ok(error_val)` from
`Err(error)` after `topics`, `data` or `publish`. Each pair has the same
SDK encoding. A sparse event map omits the void field while the nested
record retains its key.

Private helpers can take a concrete event by value or by shared reference.
For example, `fn report<'a>(env: &Env, item: &Fill<'a>) { item.publish(env); }`
receives the captured fields. Passing a literal evaluates its initializers
once, in source order, before the next argument. Passing an owned binding
moves it. A shared helper can read and publish the same event repeatedly.
The [warehouse comparison](tests/host/tests/values/wire/owned_handles.rs)
forwards an owned `Change` to a shared helper. Event handles stay inside
the contract and do not add a record to its public ABI.

SDK 30 map payloads omit fields whose wire value is void by default.
`Some(0)` and `false` retain their keys. Use
`#[contractevent(data_format = "map", sparse = false)]` to retain a
key with a void value. The SDK also accepts `sparse = "false"`. This matters to callers that consumed the earlier
dense output. Stored records keep their existing keys. `"vec"` keeps
all positions and accepts up to 13 data fields, independently of the
topic limit. A map may have more than 13 fields. `"single-value"` can carry a single field or just void when
there are only topics. See [the event comparison](tests/parity/eventmaps/contract.rt).

#### Borrowed fields and topic limits

An event can borrow a topic or a data field. Declare named lifetimes on
the event and pass a shared reference when constructing it. Lifetime
bounds may appear inline or in a `where` clause. Mutual bounds allow
two fields to share a lifetime. A field requiring `'static`, directly
or through a chain of bounds, accepts a shared reference to an integer
or Boolean literal or a named scalar constant. The same requirement
applies to an explicit `'static` lifetime argument on a helper input or
local annotation. A runtime argument cannot supply that reference.
The [warehouse event](tests/host/tests/values/wire/owned_handles.rs)
uses `&1u32` for a fixed version and borrows the key and units locally.
Type and const parameters remain unsupported on events. `#[data]`
makes the default field placement explicit.

```rust
#[contractevent(topics = ["sale", "fill"], data_format = "single-value")]
pub struct Fill<'a> {
    #[topic]
    pub seller: &'a Address,
    #[topic]
    pub offer: u32,
    #[topic]
    pub part: u32,
    #[data]
    pub units: &'a u32,
}
```

In [`fill`](tests/parity/eventmaps/contract.rt), the rule is
`emits { Fill(seller, offer, part, *units) }`. For offer 37 and part 2
the topics are `["sale", "fill", seller, 37, 2]`. The data is the amount.
The two prefixes are part of the declaration, so leave them out of
the rule. An event with no fields can use a unit struct. Publish
`Reset` with `Reset.publish(&env)` and write `emits { Reset() }`.

SDK 30 generates a tuple of up to 13 topics, including at most two
static prefixes. With the default prefix there is room for 12 indexed
fields. Use `topics = []` for 13 indexed fields. These limits describe
the SDK event declaration. Legacy free-function events allow four topics.

#### Older event calls

When porting an older contract, preserve its original topic order.
The [compatibility guest](tests/parity/compat/contract.rt) calls
`e.events().publish((symbol_short!("audit"), id), id)` and declares
that expression in `emits`. With `id = 7` the log argument changes
a local to 8, the event still carries 7 and the return value is the
ledger version paired with 8. A tuple of up to 13 literal topics or
an SDK vector supplies the topic list. An empty list is valid.
This call creates no named event spec. Prefer `#[contractevent]`
for new callers that generate event bindings.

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

For an ordinary SDK loop such as `for signer in signers.iter()`, keep
the rule indexed. For example, the [signer registration rules](tests/parity/stellar/rules/multisig_1_of_n_account_contract.rules)
use `for i in 0..signers.len()` and refer to `signers.get_unchecked(i)`.
The index is local to the proof and must differ from the element name.
Run `SDK_TOOLCHAIN=1.96.0 make test-stellar`. The constructor's entry
and step proofs must pass on the same Wasm as the original migration.
The only allowed write on a step records the current signer's instance
key. Clients and stored keys stay unchanged. A filtered or transformed
iterator needs a separate argument about which element it selects.

The step starts from arbitrary storage. It cannot depend on locals created
before the loop, change the inputs, return early or contain another loop
without a fixed bound. This form proves the transition for each successful
step. Use a bounded loop for accumulators outside the supported induction
forms. The [RWA token](../examples/rwa/rwa.rt) shows ordered batch minting,
transfers, burns and freezes.

#### Match a batch of requests to offers

A dispatcher can scan offers in order, try a client call and remove
the first match that succeeds. In the [working example](tests/fixtures/batch_calls.rt)
the inner range refers to the offers **remaining at the start of that scan**.
The two index names exist only in the rules.

```rust
reads {}
calls {
    for i in 0..requests.len() {
        #[consume_on_success]
        for j in 0..offers.len() {
            if requests.get_unchecked(i).need <= offers.get_unchecked(j).capacity {
                DeskClient::new(&e, &desk).try_assign(
                    &requests.get_unchecked(i).id, &offers.get_unchecked(j).id
                )
            }
        }
    }
}
```

If the first request can use either offer, a failed call on offer 7 keeps
it available. A successful call on offer 8 removes it. The next request
then starts at offer 7 again. Equal offers occupy distinct positions.
An empty pool sends no calls. The dispatcher writes no storage of its own.
Successful callees may change their own state. The rule uses the **outer**
`try_assign(...).is_ok()` status. A successful invocation with an
undecodable reply still consumes the offer. An abort of the whole
transaction can roll back earlier changes.

Use a public unit-returning method, two vector arguments, a local copy
of the offer vector and one client bound to an address argument. Iterate
the requests in order. Inside a fresh `0..pool.len()` scan, read
`pool.get(k).unwrap()` and test the declared predicate. On outer success
call `pool.remove(k)` and `break`. The [proof](src/soroban/proof/iteration/pairs.rs)
checks both loop tests and increments, the exact removal position, the
order of the survivors and the call arguments for arbitrary indices.
It requires a reachable call with either status. The amount of work can
still grow with both input lengths. Test the resource budget separately.

#### Count new registrations

The [account constructor](tests/parity/stellar/rules/account.rules) takes
a vector of public keys. Its registration loop inserts a unit marker only
when the key is missing. It counts those insertions, then saves the count
once and returns `Ok(())`. These entry and item rules use the same vector
as `for signer in signers.iter()` in the body.

```rust
reads {}
traps_if { signers.is_empty() }
modifies { instance[DataKey::SignerCnt] }
ensures { instance[DataKey::SignerCnt].unwrap() <= signers.len() }
reads { for i in 0..signers.len() { instance[DataKey::Signer(signers.get_unchecked(i))] } }
modifies { for i in 0..signers.len() { instance[DataKey::Signer(signers.get_unchecked(i))] } }
ensures { for i in 0..signers.len() { instance[DataKey::Signer(signers.get_unchecked(i))].is_some() } }
```

For input `[A, A, B]` an empty table gains two entries. If `A` was already
present it gains one. This is why a claim equating the saved count to the
input length would fail. The [induction check](src/soroban/proof/iteration/membership.rs)
starts with count zero. At position `i` it proves that the count increases
exactly when the marker was absent and that every other key retains its
membership. The count stays between zero and the number of positions
visited. Both increments fit in `u32` because the loop continues only while
`i < signers.len()`.

Use separate tagged keys for the marker table and the scalar count. Keep
the empty-input rejection before the zero initializer, and the count write
after the loop. The entry claim can inspect the count and the item claim
can inspect the marker table. This proof form rejects `old(...)` and
cross-phase storage claims. The [registration tests](tests/sdk_syntax/membership.rs)
also cover persistent and temporary storage.

### Checking an unsigned range sum

For a contract that totals the indices before a checkpoint, use a
checked accumulator starting at zero.

```rust
#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Checkpoints;

#[contractimpl]
impl Checkpoints {
    pub fn total(n: u32) -> u32
        reads {}
        requires { n <= 92682 }
        traps_if { n > 92682 }
        ensures { (result as u64) == ((n as u64) * (n as u64) - (n as u64)) / 2u64 }
    {
        let mut total = 0;
        for i in 0..n {
            total += i;
        }
        total
    }
}
```

`total(5)` returns 10. `total(92682)` returns 4,294,930,221 and
`total(92683)` traps on overflow. The method makes no host calls,
changes no ledger state and requires no signer. For a complete example,
run `SDK_TOOLCHAIN=1.96.0 make test-stellar` and inspect
`target/stellar/latest/reviewed/alloc.rt`. That guest first collects
the indices into a temporary Rust vector and then consumes it.

The [compiler](src/soroban/proof/iteration/summation.rs) accepts only
the complete reduction with one unsigned input and the same output
type, a unit step, a checked addition and no other effects. The `u32`
guest computes the result in a single widened lane and checks the
range before packing the result. The `u64` form uses the loop at runtime.
In each proof pass the compiler checks the invariant
`2 * total + i == i * i` and the decreasing distance to the limit.
The six saved queries in `induction/total/` accompany `total.smt2`
when building the direct example with `--smt-dir`. Wrapping addition,
changing the range or doing extra work in the loop requires separate
verification. The proof covers arithmetic and control flow. The host
also enforces its CPU and memory limits.

### Checking what happens after an SDK vector loop

A fold carries a value from one iteration to the next. In the
[Merkle distribution](tests/parity/stellar/rules/merkle_distribution.rules),
`__constructor` stores the root and token address and requests the funding
transfer. In `claim`, the loop over `proof: Vec<BytesN<32>>` updates a
local digest. The contract compares the final digest to the stored root
before requesting payment. These clauses describe the duplicate check
and the effects of a successful claim.

```rust
traps_if { old(instance[DataKey::Claimed(index)]).is_some() }
modifies { instance[DataKey::Claimed(index)] }
calls { token::transfer(old(instance[DataKey::TokenAddress]).unwrap(),
                        env.current_contract_address(), receiver, amount) }
ensures { instance[DataKey::Claimed(index)].is_some() }
```

The [vector proof](src/soroban/proof/iteration/fold.rs) accepts a forward
walk over an unchanged SDK vector argument. The step can build local byte
buffers and update one 32-byte accumulator with `sha256` or `keccak256`.
It cannot use a second carried value, escape early, access storage or
call another contract. The verifier checks an arbitrary index and the
advance by one. An empty vector preserves the seed. For a nonempty vector,
the verifier executes the last step on the seed for one item or on an
arbitrary typed predecessor for a longer input. The remaining statements
must satisfy the rules for every possible successful response.

The two Groth16 examples use a [paired traversal](src/soroban/proof/iteration/zip.rs)
in `verify_proof`. Both the [BLS12-381](tests/parity/stellar/rules/groth16_verifier_contracts_bls12_381_verifier.rules)
and [BN254](tests/parity/stellar/rules/groth16_verifier_contracts_bn254_verifier.rules)
methods require one more key entry than public inputs. Entry zero supplies
the seed. The loop pairs input `i` with entry `i + 1` using
`public_inputs.iter().zip(verification_key.ic.iter().skip(1))`.
The first pair consumes two entries on the right. Later pairs consume one.
The verifier proves this bound on the inner iterator and checks that
`Ok` carries the final SDK Boolean unchanged. Either Boolean is possible.

Both checks run on the source and the decoded Wasm. Each requires a
feasible successful execution with zero or one iteration in the host
model. This witness places no length limit on the universal check or
the guest. SDK operations can fail. Their results are opaque, so the
proofs cover control flow, ledger access and call arguments without
establishing Merkle membership or the validity of a Groth16 proof.
Other loop shapes need a separate proof or a [bound](#bounded-loops).

### Local growable vectors

The SDK `Vec<T>` is the type for contract parameters, results and ledger
values. Inside a method, Rust's `alloc::vec::Vec<T>` can hold temporary
work. Keep the two names distinct when importing both. The ordinary Rust
build needs the SDK's `alloc` feature. For a traversal with a runtime
length, add a bound unless the loop matches a supported proof above.

```rust
extern crate alloc;
use alloc::vec::Vec as Buffer;

#[contract]
pub struct Work;

#[contractimpl]
impl Work {
    pub fn sum(count: u32) -> u32
        reads { }
    {
        assert!(count <= 5);
        let mut jobs: Buffer<u32> = alloc::vec![];
        #[bounded(5)]
        (0..count).for_each(|i| jobs.push(i));
        #[bounded(5)]
        jobs.into_iter().sum()
    }
}
```

`sum(5)` returns `10`. `sum(0)` returns `0`. Both run without authorization,
storage or events. Clones keep their old value when the receiver changes.

A private buffer of single-word elements can stay in Wasm memory
when the compiler can bound every snapshot. This also applies to
eligible local queues, linked lists and binary heaps. Each write uses a
fresh range. An insert at the end is valid. Removing that position traps.
In a bounded loop, each iteration can reuse the same instructions with
distinct addresses and its own live length. The total reservation for
these snapshots is limited to 64 KiB per method. Unbounded growth,
host inputs and unsupported elements keep the usual host representation.
The [scratch proofs](tests/compiler_proofs/linear/growing.rs) examine
the emitted copies, the changed element and the original contents.

Both objectives can keep a private scalar newtype or two 32-bit fields
in one Wasm word when all callers agree on its representation. Checked
parameters, public records and stored values retain their SDK encoding.
Small local ordered maps and sets can use sorted snapshots of scalar
keys and values. A [byte or vector result](tests/internal/vector_outputs.rs)
can stay private through edits and materialize once at the SDK boundary.
The compiler tracks the live length separately from the reserved space.

The compiler can also keep an [isolated SDK map](tests/internal/singleton.rs)
with a single scalar entry in one word. Both operands are evaluated before
the write, and the checked lookup still distinguishes a missing key from
a zero or false value. A [checked record argument](tests/internal/record_arguments.rs)
used only for projections can share one validated snapshot. This includes
an eligible record inside a tagged union. An unused field must still pass
its normal SDK check. Escaping records retain their wire representation.

Both objectives can share [one numeric reader](tests/internal/wide_reads.rs)
across several boxed integer types. On a miss it serializes the value and
copies the payload after its four-byte XDR discriminant. The two slots
hold the full object handles and up to 32 bytes each. Small values skip
serialization. A module with a raw memory observer or an explicitly
requested accessor keeps its ordinary host calls.

With `--optimize-for memory`, some closed methods can also keep result
payloads and enum fields in private Wasm globals. For example, the
[field parser](tests/parity/fields/contract.rt) can use twelve words
in place of an entire page. This plan requires a module without host
imports, one known destination per writer, aligned accesses and a
bounded private area. A dynamic index still goes through a checked
read. The [scratch tests](tests/internal/scratch_words.rs) exercise
every slot and compare the parser against the ordinary memory layout.

A separate [mixed layout](tests/internal/mixed_words.rs) can keep up to
six private words in globals when only some of the entry points need
a page. A method with a bulk operation still allocates before use.
Short immutable vectors can use a few pushes on a path that would
otherwise need a whole page. The [planner](tests/internal/page_vectors.rs)
limits both the tuple size and the aggregate pushes along a call path.
Compare the two objectives on the same workload because extra host
dispatch can cost more CPU.

An empty vector filled with `extend(start..end)` or
`(start..end).for_each(|i| jobs.push(i))` and consumed once by
`for i in jobs` can skip the allocation. It captures the endpoints
before the consuming loop. A read of `jobs.len()` in between keeps
the original buffer. The two implementations have different resource
costs. For known guest layouts, `with_capacity`, `capacity`, `reserve`,
`reserve_exact`, `try_reserve`, `try_reserve_exact`, `shrink_to` and
`shrink_to_fit` track a logical capacity. A zero-size item needs no
storage. A request beyond the guest layout limit fails, and the fallible
forms preserve the buffer on failure. The length of `spare_capacity_mut()`
is the unused space. This model cannot predict host resource exhaustion
or allocation failure on a real machine.

To edit a copy of SDK bytes, use `let mut copy = src.to_alloc_vec();`.
For `src = [0x41]`, changing `copy[0] ^= 255` and appending `0x123u32
as u8` produces `[0xbe, 0x23]`. `Bytes::from_slice(&env, &copy)` returns
that copy as an SDK value. The [snapshot example](tests/parity/backlog/contract.rt)
also returns the original input unchanged. No storage writes are needed.

| Task | Forms |
| --- | --- |
| Start a vector | `alloc::vec![]`, a list or fixed repeat, `new`, `default`, `from` an array, `to_vec` on a slice, `collect::<Buffer<_>>()` |
| Grow it | `push`, `insert`, `extend`, `extend_from_slice`, `append` from a distinct mutable vector |
| Reduce it | `pop`, `truncate`, `split_off`, `remove`, `swap_remove`, `clear` |
| Visit items | Indexing, `as_slice`, `iter`, `iter_mut`, `into_iter` and a direct `for` loop |

Give empty buffers an element type or let a subsequent insertion supply
it. `pop` returns `None` on an empty vector. `remove` preserves order.
`swap_remove` fills the hole with the last item. An out-of-range removal
traps before the caller receives any value. The [backlog contract](tests/parity/backlog/contract.rt)
exercises both byte storage and a collection taken from an SDK vector.

In the [batching example](tests/parity/batching/lib.rs), `labels(5)`
grows the vector with a serial number for each new item, truncates to
three and repeats positions 1 and 2. It returns SDK bytes
`[7, 8, 11, 8, 11]`. Requesting six labels traps. Existing values,
including the copy taken by `extend_from_within`, keep their order.

* `push_mut`, `insert_mut` and `as_mut_slice` permit local element edits.
  `pop_if` can edit the last element even if it keeps it.
* Use `resize` or `resize_with` to grow or truncate. For a runtime
  length, bound the growing loop with `#[bounded(N)]`. A literal target
  up to 64 supplies its own bound.
* `retain`, `retain_mut`, `dedup`, `dedup_by` and `dedup_by_key` visit the
  applicable items in order. A capture-free filter, update and deduplication
  chain can share a traversal. Each original bound still applies.
* Consume `drain`, `splice` and `extract_if` immediately in the supported
  collection or drop forms. `into_flattened` joins fixed-size rows.
  See [the tests](tests/parity/tests/batching.rs) for ranges, predicate
  effects and the original vector after removal.

[Reservations](tests/parity/reservations/lib.rs) shows local storage
transfers through `into_raw_parts`. For `seal(3, 8)` the original pointer
and the returned pointer compare equal, the length is 2, the capacity
is 5 and the sum is 11. Pointer ranges and simple offsets compare positions
within a recognized buffer. There is no public pointer type, general
address arithmetic, pointer dereference or raw storage reconstruction.
The example returns observations and leaves the ledger unchanged.

### Double-ended queues

Use `alloc::collections::VecDeque` for a local queue. Enable the SDK's
`alloc` feature on the Rust side. In the [queue example](tests/parity/ring/lib.rs)
`roll(1, 1)` changes `[1, 2, 3, 4, 5]` into `[2, 3, 4, 5, 1]`.
The returned first and last tickets are 2 and 1, and `as_slices` gives
lengths 4 and 1 in this layout. Use `as_mut_slices` to edit both runs
or `make_contiguous` for one mutable run.

`push_front`, `push_back`, conditional pops, rotation, indexed insertions
and removals preserve logical order. A swap removal moves one endpoint
into the hole. `range` and `drain` also use logical indices. The
[tests](tests/parity/tests/ring.rs) check duplicate search keys,
wraparound, split and append, reservations, filtering and shrinking.
Keep the queue in a named local with a known element layout. Physical
splits and comparator probe order follow Rust 1.96.0 for the tested
operation sequences. They can change when the toolchain changes.
Use an SDK vector for a stored queue or contract argument. These
examples require no authorization or storage.

### Linked lists and priority queues

With the SDK's `alloc` feature, import `alloc::collections::LinkedList`
for a line of tickets. [Handoff](tests/parity/handoff/lib.rs) inserts a
rush ticket at the front and a follow-up at the back. `route(17, 5)`
returns `(5, 18, 17, true)` after removing both ends, reading the
remaining ticket and clearing the list. `split_off` transfers the suffix,
`append` empties the donor, and `extract_if` can inspect and change a
ticket before deciding whether to remove it. Collect the extracted items
directly or discard the iterator. A list has no slice or capacity interface.

Use `alloc::collections::BinaryHeap` to select the largest item.
[Priority](tests/parity/priority/lib.rs) returns `(9, 7, true)` from
`dispatch(7, 9)`. Changing the root through `peek_mut` restores heap
order before the next observation. Iteration and `into_vec` expose the
heap layout. For ascending prices, `ranked(3, -2, 5)` uses
`into_sorted_vec` to return `(-2, 3, 5)`. The [verified source](tests/parity/priority/contract.rt)
bounds the sort by three elements and the filter by two. Choose bounds
for your own input. Keys need a built-in comparison. A custom `Ord`,
an escaping `PeekMut` guard and `PeekMut::pop` are outside the direct
forms here. Capacity tracks the wasm32 layout and allocation history.
This does not simulate host memory exhaustion.
Neither owner can be stored or passed to an SDK
caller directly. Return its elements or convert them to an SDK value.

An occupied map entry gives access to the stored value. A vacant
entry gives access to its proposed key. [Awards](tests/parity/awards/lib.rs)
uses both. `claim(1, 5)` takes the existing amount 5 and `claim(7, 5)`
returns the missing key 7. `cancel(5, 2, 1)` reads the highest bid,
changes it and removes that very entry with `PeekMut::pop`. It returns
`(5, 1, 2)`. Keep an entry or mutable peek within the lifetime of its
local owner. Finish the edit before another operation on the collection.

### Ordered collections

Use `alloc::collections::{BTreeMap, BTreeSet}` for work sorted by key.
The [settlement example](tests/parity/indexing/lib.rs) credits three
accounts. Equal keys refer to a single entry.

```rust
let mut amounts = BTreeMap::new();
amounts.insert(a, 5u32);
*amounts.entry(b).or_insert(0) += 7;
amounts.entry(c).and_modify(|v| *v += 11).or_insert(11);
```

With `a = b = c = 1i32` the balance at key 1 becomes 23. `settle(1, 1, 1)`
returns `(22, 1, 23)` for its order checksum, account count and first
account's balance. The example uses no storage keys and needs no signer.

The [paired tests](tests/parity/tests/indexing.rs) exercise splitting and
appending maps, set operations, duplicate keys and sorted traversal.
Use types whose ordering the backend can preserve, including integers,
booleans, characters and compatible tuples, arrays and vectors. Entry
borrows must remain local. The proof model reconstructs the order of
small scalar maps. Beyond its finite term and visit limits it can lose
precision, so a valid assertion may be inconclusive. Convert a collection
to SDK values before exposing the result or writing storage.

The [receipt contract](tests/parity/buffers/lib.rs) initializes a boxed
slot with `Box::write`, pins a balance and charges a fee. `settle(5, 2)`
returns 3. `route(5, 2, true)` transfers the items through a boxed slice
and returns `(2, 5)`. The compiler tracks local ownership and initialized
cells. Boxed values, pointer positions and downcast state stay inside
the method. Return the SDK payload, never a pointer. These collections
do not allocate ledger entries.

### Fixed arrays

Use `[T; N]` for a local group of exactly `N` items. Private helpers can take
a shared reference and infer a const generic length. This SDK method
returns `Some(91)` for `pick(17, 91, 1)` and `None` for `pick(17, 91, 2)`.

```rust
fn read<T: Copy, const N: usize>(a: &[T; N], index: u32) -> Option<T> {
    a.get(index as usize).copied()
}

pub fn pick(a: u32, b: u32, index: u32) -> Option<u32> {
    read(&[a, b], index)
}
```

Place `pick` in `#[contractimpl]` and `read` outside it. The
[array guest](tests/parity/arrays/contract.rt) also demonstrates the
index operator, which traps on an out-of-range index. In an assignment
like `row[i] += delta` the right side runs before the index. A failed
bound check or overflow aborts the call. A copy made before a mutation
retains its old elements. In a bounded loop this also applies across
iterations. The compiler can reuse the loop instructions when the
addresses of the private copies advance by a fixed amount. Each
iteration still gets its own space and an extra true guard after the
limit still traps.

* Construct with `[a, b]`, `[expr; N]` or a typed `core::array::from_fn`.
  A repeated expression runs once, including at length zero. Supply an
  element type for an empty literal. Use `map`, `contains`, `first`, `last`,
  `get`, `len` and `is_empty`. Local updates include `fill`, `swap`, `reverse`
  and copying or cloning a whole equal-length slice. A shared `iter()`
  supports `copied`, `cloned` and borrowed callbacks.
* Computed arrays have at most 256 elements. A repeated literal byte can
  initialize a buffer up to 65,536 bytes. A callback expansion has a
  16,384-instruction limit. Lengths up to 64 give traversal a verification
  bound automatically.
* A fixed array stays local. Use `BytesN::from_array`, `Bytes::from_slice`
  or `Vec::from_array` at a boundary. The compiler can keep private
  slices, scalar arrays and edited byte arrays in linear memory. Each
  update uses fresh space and stays visible through its owner. A local
  `let mut row = [3u8, 5]; row[0] = 7; Bytes::from_slice(&env, &row)`
  returns the two bytes `[7, 5]`. A single conversion at the end can copy
  just the final buffer to the host. An incoming SDK `BytesN` still
  requires object and length checks.
* Several edits to borrowed windows of a fixed array can share one
  private copy routine. It writes the prefix, replacement and suffix
  straight into the fresh output. The old array remains readable. For
  example, reversing `row[1..3]` in `[1, 2, 3, 4]` produces
  `[1, 3, 2, 4]` and leaves a previous copy unchanged. The
  [writeback examples](tests/compiler_proofs/linear/writebacks.rt)
  use runtime bounds, byte arrays and mutable chunks.
* This optimization needs known capacities, bounded control flow, at
  most 64 KiB of private working space and no calls that could expose
  or overwrite a live buffer. Certain private scalar helpers are safe.
  For an immutable array of single-word values, a private helper can
  also read a length and an address when every caller agrees on the
  layout. The caller keeps its snapshot while the helper uses a
  separate area. The helper may return a scalar such as `Option<u32>`.
  Nested calls, escaping buffers and incompatible callers keep the
  ordinary SDK path. `Vec::from_array(&env, row)` still creates a
  genuine SDK vector. Run [Pace](../examples/pace/README.md) to exercise
  the sort and rank strategies on five laps. Both find `60_000` ms for
  the first recorded time. The number of
  temporary host objects can change. Never use an object handle as a
  persistent identifier. Local changes have no effect on a stored
  key until a write. A public parameter or stored value of a new SDK type
  would require an interface or data migration.

#### Slices and ranking

[Assembly](tests/parity/assembly/lib.rs) uses stable sorting for bids
and tickets. `tickets(7, 4, 1)` preserves the input order because all
three items tie under the remainder key. `cached(3, 2, 1)` returns
`(1, 2, 3, 3)`, including a count of one key computation per item.
These are small guest-side sorts. Budget the cost for the largest
input accepted by your contract. The examples also copy and concatenate
slices and normalize ASCII bytes without changing the SDK interface.

Select a range with `&row[start..end]`. The endpoints are Wasm32 indices.
A reversed or out-of-range selection traps. `row.get(start..end)` returns
`None` for either case, including an inclusive upper bound of `usize::MAX`.
Use `&mut row[start..end]` to edit the same elements. For example,
`row[1..].reverse()` changes `[2, 3, 5, 7]` to `[2, 7, 5, 3]`. The
[slice guest](tests/parity/slices/contract.rt) shows `get_mut`, `each_ref`,
`each_mut`, `fill_with`, prefix and suffix checks, stripping, rotating and
swapping equal-length windows. `copy_within` reads the original range even
when the destination overlaps it. A rotation by more than the length traps.

Use `split_at_mut_checked` for a caller-supplied boundary. With `mid = 2`
this returns `Some((3, 7))`. With `mid = 5` it returns `None` and performs
no writes. `split_at_mut` traps on that second input.

```rust
pub fn ends(mid: u32) -> Option<(u32, u32)> {
    let mut row = [2u32, 3, 5, 7];
    let Some((left, right)) = row.split_at_mut_checked(mid as usize)
        else { return None };
    left.reverse();
    right.reverse();
    Some((row[0], row[2]))
}
```

For a moving boundary, bind a mutable slice reference. This returns
`(3, 1, 2)` for `(2, 3, 4)`. Each write reaches its original position.
The two outer entries stay unchanged. There is no storage access.

```rust
pub fn inside(a: u32, b: u32, c: u32) -> (u32, u32, u32) {
    let mut data = [9u32, a, b, c, 3];
    let mut view = &mut data[1..4];
    let start = view.split_off_first_mut().unwrap();
    let end = view.split_off_last_mut().unwrap();
    let middle = view.split_off_mut(..1).unwrap();
    *end = *start;
    *start = middle[0];
    middle[0] = *start ^ *end;
    (data[1], data[2], data[3])
}
```

Pass a shared slice to a private helper to reuse the same code for
several lengths. An empty range is allowed. In this example the caller
checks that the requested prefix fits the four-byte array.

```rust
#![no_std]
use soroban_sdk::{contract, contractimpl, Bytes, Env};

fn snapshot(e: &Env, page: &[u8]) -> Bytes {
    Bytes::from_slice(e, page)
}

#[contract]
pub struct Header;

#[contractimpl]
impl Header {
    pub fn byte_prefix(e: Env, n: u32) -> Bytes
        reads {}
        requires { n <= 4 }
        traps_if { n > 4 }
        ensures { result.len() == n }
        ensures { n == 0 || result.get_unchecked(0) == 1 }
    {
        let row = [1u8, 2, 3, 4];
        assert!(n <= 4);
        snapshot(&e, &row[..n as usize])
    }
}
```

For `n = 2`, `byte_prefix` returns `01 02`. A second call accepts a
different length without changing the public ABI. The [slice tests](tests/sdk_syntax/vector_extend.rs)
also pass typed elements and reborrow a slice in another helper.

Use `split_off(..n)`, `split_off(..=n)` or `split_off(n..)` on a
shared slice held in a mutable binding. A successful call returns the
indicated interval and advances the binding to the rest. A bad cut
returns `None` and leaves it unchanged. `split_off_first` and
`split_off_last` yield one element or `None`. Add `_mut` to edit
the detached part of a mutable slice. Finish using these references
in a separate statement before accessing the owner again. See the
[offcuts example](tests/parity/offcuts/contract.rt).

The [mosaic guest](tests/parity/mosaic/contract.rt) also shows these views.

* Destructure the split into two names. In an `Option` method,
  `let (a, b) = row.split_at_checked(i)?;` returns `None` on a bad index. Each mutable part writes through
  to its original interval. Use the parent again after both last uses.
  `split_first` and `split_last` return the element first. The
  `split_last_chunk::<N>` pair has the remaining slice first.
* `as_array::<N>` requires an exact length. `first_chunk::<N>` and
  `last_chunk::<N>` need at least `N` items. Their mutable forms
  `as_mut_array`, `first_chunk_mut` and `last_chunk_mut` also return
  `None` on a length mismatch. Supply literal widths at the call site.
* `windows(n)` and `array_windows::<N>()` overlap. `chunks(n)` and
  `rchunks(n)` are disjoint and include a partial chunk. With
  `chunks_exact` or `rchunks_exact`, use `remainder` on the shared
  iterator or `into_remainder` on its mutable counterpart. A zero
  iterator width traps. `as_chunks::<N>` and `as_rchunks::<N>` split
  off a remainder and group up to 64 rows at once. Use a positive
  constant width. `as_flattened` reads the same entries in row order.
  The `_mut` variants support writes through each view.
* Byte slices use ASCII case comparison and conversion. `trim_ascii`,
  `trim_ascii_start` and `trim_ascii_end` leave interior bytes alone.
  Tab, line feed, form feed, carriage return and space count as whitespace.

For a delimiter, `split` and `rsplit` omit the matching element. Adjacent
delimiters produce empty pieces. `splitn` and `rsplitn` take a maximum
number of pieces. A limit of one returns the whole slice without calling
the predicate. `split_inclusive` leaves each delimiter at the end of
its piece. `chunk_by` groups neighbours while a two-argument predicate
holds. The [bands guest](tests/parity/bands/contract.rt) shows mutation
in each of these traversals. For example, these four readings have two
nonempty runs. The function returns `6` and does no storage I/O.

```rust
pub fn peaks() -> u32 {
    let samples = [2u32, 4, 0, 2];
    samples.split(|x| *x == 0)
        .map(|run| run.iter().copied().max().unwrap_or(0))
        .sum()
}
```

For independent caller-selected writes use `get_disjoint_mut`. Destructure
the success array at the call site or in an inline closure. You can supply
up to 16 Wasm32 indices or a literal array of ranges of the same kind,
each with both endpoints. If `i = 2` and `j = 0` this returns `Some(7)`.
A repeated position or one outside the array returns `None` with no
updates. The [pivots guest](tests/parity/pivots/contract.rt) also matches
`GetDisjointMutError::IndexOutOfBounds` and `OverlappingIndices`.
An overlap at the second index wins over a bounds error at the third.

```rust
pub fn exchange(i: u32, j: u32) -> Option<u32> {
    let mut row = [3u32, 5, 7];
    let Ok([x, y]) = row.get_disjoint_mut([i as usize, j as usize])
        else { return None };
    core::mem::swap(x, y);
    Some(row[0])
}
```

Use a sorted slice to find all positions with one price. For
`[1, 3, 3, 3, 6, 9]` and `k = 3` these bounds are `(1, 4)`. Their
difference gives the number of matches.

```rust
pub fn bounds(k: u32) -> (u32, u32) {
    let prices = [1u32, 3, 3, 3, 6, 9];
    (prices.partition_point(|v| *v < k) as u32,
     prices.partition_point(|v| *v <= k) as u32)
}
```

* `binary_search`, `binary_search_by` and `binary_search_by_key` return
  a local `Result<usize, usize>`. A miss carries the insertion point.
  The [ranking guest](tests/parity/ranking/contract.rt) checks duplicate
  hits and the sequence of probes against the pinned Rust compiler.
  Rust allows a different matching index on another release.
* Use `sort_unstable`, `sort_unstable_by` or `sort_unstable_by_key` with
  a capacity up to 20. The limit includes the backing array of a dynamic
  window. Use `is_sorted`, `is_sorted_by` and `is_sorted_by_key` to check
  order. Choose a [comparable key](#comparing-sdk-values). Explicit
  comparators must define a consistent order. `cmp` and `partial_cmp`
  give local `Ordering` and `Option<Ordering>` values. `then` evaluates
  its argument on every call. `then_with` runs its callback on ties.
  Match `Less`, `Equal` and `Greater` or return a boolean to the caller.
* `let (lo, pivot, hi) = row.select_nth_unstable(k);` selects a rank
  and gives three mutable borrows. With `[7u32, 2, 3]` and `k = 1`,
  `*pivot` is `3`. An index at or beyond the length traps. The `_by`
  and `_by_key` variants accept ordinary comparators or key functions.
  Use non-unit elements and a backing capacity of at most 16. The tests
  exercise the first minimum and maximum on ties and count the calls for
  interior ranks on Rust 1.96.0. Callers should rely only on partitioning.
* All these operations are local. Neither sorting nor borrowing grants
  storage access. Persist an SDK value explicitly if the new order is
  part of contract state.

### Scratch buffers and slice positions

Use `core::mem::MaybeUninit` for a local slot or a fixed array of slots.
Read the initialized reference returned by `write`, `write_copy_of_slice`
or `write_clone_of_slice`. For example, the [SDK guest](tests/parity/cells/lib.rs)
copies three elements into the same scratch array twice. `copy(7, 3)`
returns `(7, 7, 7)`. `copy(2, 3)` returns `(2, 7, 2)`. Other lengths
trap. A bare slot is never readable as its payload, including after
`zeroed()`. The native compiler has no unsafe initialization escape.

`element_offset` uses reference identity, even for duplicate elements.
In `locate(2)`, all four elements equal 7. The reference at index 2 is
at index 1 of the middle window. The result is `(Some(1), Some(2))`.
The [position checks](tests/parity/tests/cells.rs) compare `as_ptr`,
`as_mut_ptr` and their range forms on a common allocation. The upper
endpoint is exclusive. `wrapping_add` and `wrapping_sub` use the element
size and the guest's 32-bit byte positions. For a four-byte element,
a step of `0x40000000` returns to the initial position.

These positions are local. Keep their bindings immutable and use only
comparisons over a common allocation and layout. You cannot export a
pointer, inspect an absolute address, dereference raw memory or order
wrapped positions. Neither scratch slots nor views allocate ledger keys.

### Unicode and UTF-8

Keep scalar and byte offsets distinct. The SDK uses `String` for text in
the public interface. A local `&str` views valid UTF-8. A local `char` is
a Unicode scalar and never a surrogate. Use `char::from_u32` for a raw
code point and return a supported SDK scalar such as `u32` to the caller.

```rust
let data = word.to_be_bytes();
let s = str::from_utf8(&data).unwrap_or("");
let first = s.chars().next().unwrap_or('?');
```

With `word = 0xc3a96964u32` this reads `"éid"`. The first scalar is
`'é'`, its width is two bytes and the next boundary is byte 2.
`s.get(..1)` returns `None` and `&s[..1]` traps. `floor_char_boundary`
and `ceil_char_boundary` round byte offsets. Checked splits return
`None` for an invalid position. `Utf8Error::valid_up_to` measures the
valid prefix in bytes. `error_len` gives `None` for a truncated sequence.
Both `str::from_utf8` and `str::from_utf8_mut` have direct paths for
fixed arrays of one, two or four bytes. They keep the original bytes as
the successful view. For a two-byte field, `[b'x', 0xc2]` has a valid
prefix of one byte and no error length. The validator reads exactly two
bytes, even when a continuation follows in a neighboring field.
For four bytes,
`[b'x', 0xf0, 0x90, 0x80]` has a one-byte prefix and a truncated tail.
Using `[b'x', 0xe0, 0x9f, 0x80]` instead gives `Some(1)` for the error
length. Slices of variable length use the actual slice length.
[Parsing](tests/parity/parsing/contract.rt) combines this check with
a signed decimal field. `adjustment(0x2d313278, 3)` gives `(-12, 0)`.
Neither validation nor parsing writes storage or changes the input.

The [inscription example](tests/parity/inscriptions/lib.rs) uses
`str::from_utf8_mut` on a local byte array. `edit(0x69644142, 2)`
partitions `"idAB"` at byte 2, edits the two disjoint halves and returns
`0x49446162` (`"IDab"`). Use the resulting mutable view immediately
through an unwrap or a checked pattern. `get_mut` and `split_at_mut_checked`
can fail without editing their input. ASCII changes preserve byte length.
The [tests](tests/parity/tests/inscriptions.rs) also check reverse
`char_indices` and `bytes`, UTF-16 units and three escape formats.
These edits leave ledger and caller inputs untouched.

[Alphabet](tests/parity/alphabet/lib.rs) converts `'ß'` to two uppercase
scalars. `cases(223, 1)` reads the second `'S'` and uses the fallback
`'?'` when the lowercase iterator ends, returning `(83, 63)`. Encoding
UTF-8 and UTF-16 writes only the required part of a borrowed buffer.
`char::decode_utf16` preserves an unpaired surrogate in its error. Case
conversion, character classes and debug escapes use [the pinned Unicode
tables](tests/unicode/). The verifier evaluates literal table lookups
exactly and bounds the outputs of symbolic lookups. A claim that needs
the precise Unicode mapping of an unknown input may need a stronger
precondition.

### Searching and splitting text

Read UTF-8 through `&str`. `find` and `rfind` report byte offsets. For
`"é/a"` the slash is at 2. The [route example](tests/parity/routes/lib.rs)
also checks prefixes, suffixes and one split from either end. The
[field example](tests/parity/fields/lib.rs) uses `nth` to read one field.

```rust
let names = "é//a/";
let second = names.split('/').nth(1);
let tail = names.rsplitn(2, '/').nth(1);
let width = names.trim_matches('/').len();
```

The values are `Some("")`, `Some("é//a")` and 5. A terminator split
omits the empty field after a final separator. An inclusive split keeps
the separator with the preceding field. `lines` removes LF and CRLF and
keeps a lone final CR. `split_whitespace` recognizes Unicode white space,
including vertical tab. `split_ascii_whitespace` follows Rust's ASCII
predicate, which excludes that byte. [Margins](tests/parity/margins/lib.rs)
compares trimming one or both ends. These reads do not write storage.

A fresh `split`, `match_indices` or whitespace iterator with a fixed
nonempty pattern can answer some `nth` and `nth_back` misses from byte
lengths alone. For example, `"abc".match_indices("ab").nth(1)` returns
`None`. Each hit consumes at least two bytes. Only the selected item
needs a result tuple. Explicit iteration bounds, mutable predicates and
saved iterator positions still require normal traversal. The shortcut
does not change the public size hint or the order of argument evaluation.

Patterns can use characters, UTF-8 strings, a small local character set
or a predicate. Calls to a mutable predicate follow the scan direction.
Substring matches do not overlap. `"..."` contains one `".."` match at
byte 0 from the front and one at byte 1 from the back. Use `rmatches`
or `rmatch_indices` for the latter. A string pattern does not support
arbitrary reversal or two-ended trimming. An empty string pattern
visits scalar boundaries. Verified scans need a finite bound.

### Owned text

Use `alloc::string::String` for an editable local buffer. Give it an alias
when the SDK's `String` is also in scope. Rust guests enable the SDK's
`alloc` feature. The [heading example](tests/parity/drafts/lib.rs)
inserts a marker after `é`, prepends `"go"` and returns the byte count
and the marker's first UTF-8 byte. `heading(true)` returns `(10, 240)`
for `"goé🌟:x"`. A byte offset in the middle of a scalar cannot be used
to insert, split or truncate.

`from_utf8` and `from_utf16` preserve decoding failures. Their lossy
forms substitute the replacement character. `as_mut_str` lends the
current span for in-place edits. `into_bytes` consumes the owner. Use a
direct traversal, collection or discard for a drain. Bound operations
such as `retain` or decoding an unknown-length buffer with `#[bounded(N)]`.
`Cow<str>` and `Box<str>` support text views and transfers such as
`into_owned` and `into_string`. Variant matching on a cow and arbitrary
pointer access are outside this model. Use SDK `String` or `Bytes` at
the contract boundary. These edits are private and do not change stored
values or transfer ownership to a caller.

Use `str::to_lowercase` and `to_uppercase` for full Unicode mappings,
including expansions and context-sensitive Greek sigma. The ASCII
variants leave non-ASCII bytes intact. In [Editions](tests/parity/editions/lib.rs),
`upper(0xc4b0c39f)` interprets the four bytes as `"İß"` and returns the
UTF-8 bytes of `"İSS"`. Malformed labels use the guest's explicit empty
fallback. `prefix(1)` replaces only the first slash and returns `"a:b/"`
as SDK `Bytes`. The same guest uses `repeat`, `into_string` and
`into_boxed_bytes`. Only the final bytes cross the interface. A unique
final conversion from a bounded private byte slice can use a single
host copy. Early returns, repeated conversions or unknown sizes can
require ordinary SDK operations.

The guest uses a direct ASCII path and compressed lookup tables. A
byte below 128 cannot complete a pending multibyte character. The
verifier evaluates constant Unicode lookups from the original Unicode
17 tables. For unknown input it knows the output ranges and that
identical arguments give identical results. When establishing a successful
execution, the verifier compares each active lookup in the candidate
against the guest table. If it finds a mismatch it adds the exact entry
and asks again, including for nested case mappings. An unresolved witness
after 64 rounds or the solver time limit makes the result inconclusive.
These candidate-specific facts stay out of the universal counterexample
query. Check properties requiring specific dynamic mappings with the
[Unicode comparison](tests/unicode/).

### Numbers and parsing

The [division example](tests/parity/divisors/lib.rs) uses `NonZero` and
the corresponding fixed-width aliases. `split(17, 5)` returns quotient
and remainder `(3, 2)`. A divisor of zero traps after an explicit unwrap.
`batches(17, 0)` instead returns `None`. Use `get` to export an ordinary
integer. The [counter example](tests/parity/counters/lib.rs) keeps two
overflow policies on the same input. `advance(u32::MAX, 1)` returns
`(0, 4294967295)`. `Wrapping` retains the low bits and `Saturating`
clamps to the nearest bound. Their inner field is `.0`.

Use `str::parse` or `FromStr::from_str` to read primitive integers,
nonzero integers, booleans and single scalars. The [adjustment
parser](tests/parity/parsing/lib.rs) reads a byte prefix and matches
`ParseIntError::kind()`. With a three-byte prefix, `adjustment(0x2d313200, 3)`
returns `(-12, 0)`. A one-byte `"0"` returns `(0, 5)` for a forbidden
zero. Empty input, an invalid digit and positive or negative overflow
each have their own case. `radix(0x30313031, 4, 2)` reads `"0101"`
as a signed byte and returns `(5, 0)`. This entry point uses
`(2..=36).contains(&base)` to return `(0, 9)` on an unsupported base
before attempting the parse. For 8- and 16-bit targets, each digit is
accumulated in a `u32` and checked against the signed or unsigned limit
before narrowing. For example, `i8::from_str_radix("-80", 16)` gives
`Ok(-128)`, while `"80"` produces `IntErrorKind::PosOverflow`. The
[parser checks](tests/compiler_proofs/control/radix.rs) also exercise
invalid digits, a missing magnitude and zero in a nonzero type.
A saved, bounded field can stay in private memory for the entire parse.
Comparing its integer error kind uses an immediate code.
The boolean parser accepts `"true"` and
`"false"`. A local `.ok()?` propagates failure to the enclosing option.
The examples export plain results without changing storage or authorizing
a transfer. Parse errors and arithmetic wrappers stay local.

### Byte escapes and UTF-8 chunks

On a byte slice, `escape_ascii()` iterates over escaped bytes. A newline
becomes a backslash and `n`. `utf8_chunks()` yields the valid prefix as
a local `&str` and at most one malformed sequence as a byte slice. The
next chunk starts at the first byte outside that sequence. For example,
`chunk(0x6180c380, 4)` in the [codec guest](tests/parity/codec/lib.rs)
returns `(1, 1, 128)`. The remaining two bytes form a single valid scalar.
`segments` consumes all chunks. The [tests](tests/parity/tests/codec.rs)
also cover incomplete suffixes, overlong sequences, surrogate encodings
and the maximum Unicode scalar. An empty input yields no chunks.
This is local parsing. No SDK `String` or ledger value is created implicitly.

### Comparing SDK values

Use Rust comparison operators, `cmp`, `partial_cmp`, `lt`, `eq`, `min` or
`max` with matching types. In addition to booleans and integers, common
keys include `Address`, `MuxedAddress`, `Bytes`, `BytesN`, `String`,
`Symbol`, SDK vectors and maps. Compare tuples, arrays and slices of
supported keys in lexicographic order. The host compares objects by
content. For short symbols the compiler compares the character codes in
ASCII order. `Z < _ < a` even though the wire code for `_` is 1. See
[the ordering tests](tests/parity/tests/directory.rs). Proofs of general
object comparisons can use consistent ordering without assuming the
numeric order of host handles. A proof about the contents of an arbitrary
host object needs additional information.

The [same guest](tests/parity/directory/contract.rt) uses a module
`const WIDTH: usize = 4` and an imported name `N` with `BytesN<N>`.
`labels` returns the bytes for `first` on equal four-byte inputs. A literal
`const FIRST: &str = "first"` supplies the text. Changing a public byte
length affects the SDK spec and existing callers. For an SDK map input
built from a local array, `Map::from_array(&env, pairs)` applies the pairs
in order. The last value for a repeated key wins. In
[`prices(3, 7)`](tests/parity/removal/contract.rt) the result has
`3 → 7` and `4 → 9`. Only an explicit write would persist it.

### Patterns and guards

The [Rust 2024 guest](tests/parity/patterns/lib.rs) and its
[Rattle version](tests/parity/patterns/contract.rt) show how to combine
pattern tests. For `chain(Some(5), 2)` the addition succeeds and returns
`7`. For `chain(Some(4), 2)` it returns `6`. An absent value, zero or overflow
chooses the outer `x`, which is `7`.

```rust
let x = 7u32;
if let Some(x) = notice && x != 0 && let Some(n) = x.checked_add(step) {
    n
} else {
    x
}
```

Use `match`, `matches!`, `if let` and `while let` with literals, enum
payloads, positional or named fields, arrays, `..`, integer ranges,
`x @ pattern` and alternatives separated by `|`. The scrutinee runs once.
A guard runs on each matching alternative until one succeeds. The retry
example calls its guard twice for `3` and once for `1`. In a let chain only
successful tests introduce names for the following tests and the body.
A `let … else` block can end in `return`, `break` or `continue`.

An ordinary `let` can unpack a nested tuple in one step. The
[storage reader](tests/host/tests/values/borrowed_store/guest.rs) uses
`let (name, (bytes, revision)) = p.get::<_, (String, (Bytes, u32))>(&3u32).unwrap();`
to read one entry. The initializer runs once before the new names enter
scope. Each binding must be unique across the pattern. Use `_` to skip a
field and `mut` to change a local copy.

All alternatives bind the same names and types. A single pattern can
expand to 64 alternatives. Use a final fallback for partially constrained
products. A guard alone cannot establish exhaustiveness. Primitive
intervals are checked through their endpoints, including `u128::MAX`.
Changing an arm or a guard can change which effects run. These constructs
add no public parameters or stored keys.

### Bounded loops

For a fixed maximum, write `#[bounded(4)] for i in 0..items.len()` or
`#[bounded(10)] while condition`. The code traps if more iterations are
needed, even with `--unverified`. The maximum declared bound is 64.
Large expansions can exceed the compiler's instruction limit. Use the
same bound in per-element claims and effects.

The compiler can emit one Wasm loop with a private counter for a large
body. Smaller loops and loops needing separate scratch allocations
can expand into copies. Both forms check the condition after the last
allowed iteration. The verifier expands the bounded control flow and
checks that final condition as well. For example, a loop with bound 3
that stops at 3 may return the third result. If the condition still
holds, it traps before entering a fourth iteration. A `break` exits
immediately. A `continue` uses one iteration of the bound.

Use `#[bounded(4)] for value in items.iter()` to visit values directly.
For maps, use `for (key, value) in entries.iter()` with a bound. The
compiler evaluates the collection once and uses the host's key order.
The [iteration fixture](tests/fixtures/iteration.rt) shows vectors, maps
and bytes. With two addresses mapped to 3 and 7, `allocate` writes 3 to
the first address's persistent balance and 7 to the second's. No caller
authorization is required in this test fixture. Do not expose such a
setter for real balances. A fifth entry, a nonpositive amount or an
invalid entry causes the call to fail and the host to roll back the writes.

A successful read of an address key identifies exactly one position.
The value at that position is the same wire value as a lookup by key.
The [proof checks](tests/typed/collections.rs) also cover integer and
symbol keys. Bounds alone establish neither the key tag nor the value
tag. This rule requires a key type that preserves the entire wire key on
a round trip. It does not assume this for arbitrary record decoders.

### Build and extend an SDK vector

Use `Vec::from_iter(&env, items)` to create a Soroban vector and
`extend` to add owned items to an existing one. In the
[ticket example](tests/parity/vectors/contract.rt) the queue starts
with 1, 2 and 3. Two copies of the ticket and a reversed range with
1 filtered out give `[1, 2, 3, n, n, 2, 0]`.

```rust
let mut queue = Vec::from_iter(&env, 1u32..=3);
let original = queue.clone();
queue.extend([n, n]);
queue.extend((0u32..3).rev().filter(|i| *i != 1));
```

`original` still holds the first three items. A shared SDK vector
yields owned items, so `queue.extend(&extra)` leaves `extra` available.
Each visited element must decode to the destination item type.
`queue.append(&extra)` joins the host vectors without that per-item
check. For a borrowed Rust array, use `array.iter().copied()` or
`array.iter().cloned()`.

For a dynamic input, check its size in the contract and put a matching
bound on the consuming expression in the Rattle source. For example,
`merge` checks `extra.len() <= 4` before
`#[bounded(4)] queue.extend(&extra);`. The bound limits visited items,
including those discarded by a filter. See the
[verified examples and rejection cases](tests/sdk_syntax/vector_extend.rs).

### Iterators and early exits

[Windows](tests/parity/windows/contract.rt) checks a ticket against
both a half-open range and an inclusive grace period. `gates(2, 3, 3)`
returns `(false, true, false, false)`. The two ends of a named inclusive
iterator share its remaining items. A named SDK iterator can also consume
both ends. For `[3, 7, 19]`, `it.next()` returns `Some(3)`, `it.next_back()`
returns `Some(19)` and the remaining length is one. Cloning a supported
cursor copies its current position. Pulling from the copy leaves the
original at its own position. The [paired iterator calls](tests/conversion_methods/operation_guests.py)
include exhausted and partially consumed inputs. `seats(7, 7)` books seat 7 exactly
once. `peek_mut` edits the pending item and `next_if` consumes it only
on success. `fees(1, 5)` puts 3 back after the first rejection, adjusts
it to 4 during a second failed attempt and returns `(0, 0, 4)`.
The adjustment is local to the iterator. No storage write or event
occurs in this example.

Use an SDK `Vec`, `Map` or `Bytes` iterator, or an integer range with both
endpoints. `for x in items` and `for x in items.into_iter()` visit items
in the same order as `items.iter()`. For `BytesN` the item is the local
byte value. Ranges support both `a..b` and `a..=b`. An inclusive range
ending at the maximum integer stops before incrementing it. A reversed
inclusive range likewise stops at the minimum. `break`, `continue`,
labeled loops and `loop { break value; }` preserve the selected target.
A `continue` in a `for` loop still advances its cursor.

The [shipping example](../examples/shipping/shipping.rt) uses the Rust
SDK form below with one Rattle annotation.

```rust
let units =
#[bounded(4)]
weights.iter().try_fold(0u64, |total, grams| -> Result<u64, QuoteError> {
    if grams == 0 { return Err(QuoteError::ZeroWeight); }
    Ok(total + u64::from(Self::units(grams)))
});
```

Weights `[750, 1001, 2000]` yield five units. A zero weight ends the
traversal with an error. The contract rejects a fifth item before entering
this loop. Run `make -C examples/shipping demo` from the source checkout.

| Stage | Supported forms |
| --- | --- |
| Transform or select | `map`, `filter`, `filter_map`, `map_while`, `inspect`, `enumerate`, `cloned`, `copied`, `scan`, `flat_map`, `flatten` |
| Combine | `zip`, `chain` on owned or shared items |
| Retain state | `peekable`, `by_ref`, `fuse`, `cycle` |
| Inspect size | `size_hint`, `len` for exact-size sources |
| Collect | `collect`, `partition`, `unzip` into [local vectors](#local-growable-vectors) |
| Traverse | `rev`, `skip`, `take`, `step_by`, `skip_while`, `take_while` |
| Aggregate | `fold`, `rfold`, `try_fold`, `try_rfold`, `reduce`, `sum`, `product`, `min`, `max`, `min_by`, `max_by`, `min_by_key`, `max_by_key`, `count` |
| Compare | `eq`, `ne`, `cmp`, `partial_cmp`, `lt`, `le`, `gt`, `ge`, `is_sorted`, `is_sorted_by`, `is_sorted_by_key` |
| Search or apply | `any`, `all`, `find`, `rfind`, `find_map`, `position`, `rposition`, `next`, `next_back`, `nth`, `nth_back`, `last`, `for_each`, `try_for_each` |

The source and eager arguments are evaluated once. The callbacks run in
traversal order. Short-circuit methods stop before fetching another item.
Use `try_iter()` or `into_try_iter()` to handle invalid vector or map entries.
See [streams](tests/parity/streams/contract.rt) for a comparison of these
forms, including `take(2)` on a vector whose third element would trap.

To stop on the first malformed item, wrap the fallible cursor. This is
the SDK form of `streams.edges`.

```rust
use soroban_sdk::iter::{UnwrappedEnumerable, UnwrappedIter};
use soroban_sdk::ConversionError;

let mut it: UnwrappedIter<_, u32, ConversionError> =
    <_ as UnwrappedEnumerable<_, u32, _>>::unwrapped(xs.try_iter());
let first = it.next();
let last = it.next_back();
(first, last, it.len() as u32)
```

For `[4, 5, 6]` this returns `(Some(4), Some(6), 1)`. A single item
can be consumed only once. `streams.prefix` uses
`UnwrappedEnumerable::unwrapped(xs.into_try_iter()).take(2)`. It sums
`[4, 5, false]` to 9 without decoding the third item. A malformed item
in the first two traps. The maximum verified sum is 8,589,934,590.
Neither method changes storage or requires authorization.

For example, combine SKU prices and quantities in the SDK form below.
The [duets contract](tests/parity/duets/contract.rt) checks both lengths
before applying this bound.

```rust
#[bounded(4)]
prices.iter().zip(quantities.iter()).fold(0u64, |sum, (p, q)| {
    sum + u64::from(p) * u64::from(q)
})
```

With prices `[5, 9, 42]` and quantities `[2, 3]` the result is `37`.
`zip` pulls the left item first and stops at the shorter input. An invalid
third price can therefore trap even if the right side has only two items.
Use a length check if a mismatch should abort. `chain` finishes the left
input and then visits the right. Reversing the chain reverses both inputs
and visits the right first. Both item types must match. Map mutable items
to owned values first. These examples have no storage or caller effects.
Callbacks such as `inspect` run only when their stage processes an item.

A local iterator can keep its place between consumers. This Rust form
uses the first three entries of the [trails example](tests/parity/trails/contract.rt).

```rust
let row = [4u32, 2, 7];
let mut it = row.iter().copied().peekable();
let first = it.peek().copied();
let total = it.by_ref().take(2).sum::<u32>();
let remaining = it.next();
```

The results are `Some(4)`, `6` and `Some(7)`. Repeated peeks reuse
the buffered value. `min_by_key` keeps the first smallest key and
`max_by_key` keeps the last largest one. Both compute one key per
item. For batch prices a `scan` can update a running balance and stop
at the first `None`. None of these operations writes contract storage.
A callback can still change the caller's local state or access the host.

Use a forward iterator after binding it to a name. Put `rev` before the
binding. Reverse `skip`, `take`, `step_by`, `enumerate`, `zip` and
`rposition` need an exact guest length. Reversing a zip drops the excess
tail of the longer input before pairing entries. For example,
`[4u32, 9, 2].iter().zip([7u32, 8].iter()).rev()` yields `(9, 8)`
then `(4, 7)` as borrowed pairs. A preceding `inspect` can observe a
discarded entry.

Use `size_hint` to inspect a fresh pipeline without invoking callbacks.
For `(0u64..=4294967295).size_hint()`, the guest lower bound saturates
at `usize::MAX` and the upper bound is `None`. An already bound cursor
retains a length only for exact-size sources. Use `cycle` on a fresh
clonable source with a finite consumer. `flat_map` accepts a collection,
an outcome or a closure with a range body. Use an explicit bound when
inner lengths vary. A cycle or flatten operation can require bounds on
both the outer traversal and individual pulls.

The Rust `usize` and `isize` local
spellings use 32-bit words on this target. Use concrete Soroban types for
public arguments. Numeric `sum` and `product` use the item type and checked
arithmetic. `step_by(0)` traps. New control flow changes neither the public
signature nor existing keys. Early exit can change which host calls run.

For verification the bound counts inspected source items, including rejected
items. Small literal ranges and direct literal `take` limits can supply it
automatically. A `filter` before `take` may visit the entire source. Put an
explicit `#[bounded(N)]` on the terminal expression in this case. The
[terminal vector proof](#verifying-a-vector-loop) still needs its indexed
loop shape and a separate item rule. Dynamic loops outside the supported
proof forms need a bound for verification.

### Format SDK values

The [receipt example](tests/parity/drafts/lib.rs) uses a literal template.
It formats the same batch twice and counts evaluation of its input.

```rust
let mut calls = 0u32;
let s = alloc::format!(
    "{{{order}}} paid={} batch={data:?}/{data:?}",
    paid,
    data = { calls += 1; batch }
);
(Bytes::from_slice(&e, s.as_bytes()), calls)
```

With order 7, a paid order and the two bytes `AZ`, the output is
`{7} paid=true batch=Bytes(65, 90)/Bytes(65, 90)` and the count is 1.
This method uses no storage or authorization. It proves the single
evaluation and a length bound. The [paired test](tests/parity/tests/drafts.rs)
checks the bytes, including the empty batch.

Use `extern crate alloc` in Rust and enable the SDK's `alloc` feature.
Guest `{:?}` follows the Wasm implementations. For example, an address prints
as `Address(..)`, an SDK symbol as `Symbol(..)` and an object-backed number
can show its transient guest handle. Collection formatting shows the
individual `Ok` or `Err` results of guest iteration. These labels are
diagnostics. Use XDR for a stable encoding. The verifier treats dynamic
rendered bytes as opaque. Host tests compare the actual rendered bytes.

Arguments can be positional, named or captured from a local. Double braces
emit one brace. Plain `{}` supports local text, booleans and signed and
unsigned 32-, 64- and 128-bit integers. The [settlement examples](tests/parity/drafts/lib.rs)
format the full decimal value, including `i128::MIN`. A malformed entry
between two valid `Vec<u64>` values renders `Err(Error(Value, UnexpectedType))`.
`Map` reports `Err(ConversionError)` for a bad key or value. Both continue
at the next position.

For `Vec<Val>` the guest captures each field in template order before
allocating the output. In `drafts.batches` the second vector appears twice.
A repeated object can show different handles at each occurrence.
`drafts.preview` decodes a `ContractContext` and formats it immediately
with a literal prefix. That order lets the guest read its argument handles
before allocating temporary objects. `drafts.combined` uses a context,
a raw vector and the same context again in one template. With one empty
`Bytes` object in each list, its paired test observes handles 8, 10 and 12.
The guest validates the redacted address and function name as well.

Staging preserves directly adjacent checked decodes and local copies.
It keeps the original evaluation order of separate decodes, then reads
each list in display order. Intervening host calls, separate templates,
record mutations and object-backed map fields can change the numbers.
Never persist or compare them as stable identities.
The [tested types](tests/conversion_methods/debug_guests.py) use `{:?}`
without width, precision or alternate formatting. Custom Rust formatters
and arbitrary generic element types can require the ordinary SDK build.

### SDK conversion traits

The [SDK conversion inventory](tests/parity/#sdk-conversion-inventory)
pins 387 `TryFromVal` declarations in the SDK 30.1.0 Wasm documentation.
Two guests exercise 231 declarations expressible with public contract
types. The inventory records the other 156 with their raw environment types. The SDK supplies identity copies for `()`,
`bool`, `Error`, `i32`, `u32`, `i64`, `u64`, `i128` and `u128`. For example,
`<u32 as IntoVal<Env, u32>>::into_val(&n, &e)` returns `n`.
Use `clone()` when a handle such as `Symbol` has no identity conversion.

#### Search a vector using a private key

The SDK methods `Vec::contains`, `first_index_of`, `last_index_of` and
`binary_search` accept an item through `core::borrow::Borrow<T>`.
A [roster](../examples/roster/) keeps plain `u32`
identifiers in its vector. Its private `Ticket` supplies the identifier
and rejects zero before the search.

```rust
impl Borrow<u32> for Ticket {
    fn borrow(&self) -> &u32 {
        assert!(self.0 != 0);
        &self.0
    }
}
```

For the sorted list `[1, 3, 3, 8]`, searching for `Ticket(3)` returns
`Some(1)` for the first index and `Some(2)` for the last. The
[host comparison](tests/host/tests/values/roster.rs) checks the SDK and
direct Wasm with empty vectors, duplicates, insertion points and zero.
Run `make test-host`. The lookup uses the borrowed value immediately.
Pass the wrapper by value. The implementation does not add a wire type,
change insertion or grant a mutable reference into the SDK vector.

#### Choose the conversion type in a generic helper

A helper can name the exact target of `IntoVal`. For example, use this
signature when a deployment salt must fit in 32 bytes.

```rust
fn salt<S: IntoVal<Env, BytesN<32>>>(e: &Env, source: S) -> BytesN<32> {
    source.into_val(e)
}
```

Calling `salt(&e, bytes)` with `bytes: BytesN<32>` returns the same bytes.
A `BytesN<31>` argument fails at compile time, even when a helper ignores
it. A private wrapper can implement the conversion for the required width.
A conversion to `Val` alone does not satisfy this bound.

[Runnable policies](tests/typed/conversions/user/targets.rs) exercise
`IntoVal`, `FromVal`, `TryIntoVal` and `TryFromVal` with different endpoints,
including type and const parameters. Run
`cargo test --locked --test typed -- conversions::user::targets`.
The level example accepts `100` and rejects `101`. A fallible conversion
can name its error as `T::Error` when a single bound supplies that type.
Use `<T as TryFromVal<Env, u32>>::Error` to select one endpoint explicitly.
The compiler checks these bounds on private instances. They add no public
types, ledger entries or calls at runtime.

Where a fallible bound uses `Error = E`, a known source and destination
can also determine `E`. This matters when the caller checks only success.

```rust
fn checked<T, E>(e: &Env, t: T) -> Result<Val, E>
where
    T: TryIntoVal<Env, Val, Error = E>,
{
    t.try_into_val(e)
}
```

With `n: u32`, `checked(&e, n).is_ok()` evaluates to `true`. Either
omit the type arguments or write `checked::<_, _>(&e, n)`. A map can
encode infallibly but still reject a non-map when decoding. Each bound
selects its own implementation. If two bounds use the same `E`, their
error types must agree. Supply an explicit argument when a source or
destination remains unknown. The compiler does not infer the input type
from an error. See the [inference cases](tests/typed/conversions/user/inference.rs)
in the same test group.

#### Define a private SDK conversion

The [stock room](../examples/quantity/) stores a plain `u32`. A private
`Quantity` accepts only values in `0..=10_000`. A contract upgrading an
existing ledger entry can keep the same tag and enforce a new business rule
whenever it reads the entry.

```rust
struct Quantity(u32);

impl TryFromVal<Env, Val> for Quantity {
    type Error = ConversionError;

    fn try_from_val(e: &Env, raw: &Val) -> Result<Self, Self::Error> {
        match u32::try_from_val(e, raw) {
            Ok(n) if n <= 10_000 => Ok(Self(n)),
            _ => Err(ConversionError),
        }
    }
}
```

A typed `let n: Result<Quantity, ConversionError> = raw.try_into_val(&e);`
calls the same body. `Quantity::from_val(&e, &raw)` unwraps its reply
and traps on rejection. A separate implementation for the reverse
direction controls writes. The complete example implements
`TryFromVal<Env, Quantity> for Val` so a write also enforces the limit.

Declare `TryFromVal`, `TryIntoVal`, `FromVal` or `IntoVal` with a
private struct or enum as one endpoint. For a generic implementation,
bind the type and const parameters in declaration order on that owner.
The compiler rejects overlapping blanket and explicit implementations.
A direct `IntoVal` method supplies only that direction. The local type
stays out of the public specification. Use a wire type in the signature
and convert inside the contract. Use `#[contracttype]` to define a
public SDK type with its standard representation.

The [packet example](tests/host/tests/values/wire/generic_codecs.rs)
uses `Map<Packet<u32>, Packet<bool>>`. It writes a numeric key and a
Boolean value using the same conversion body. `TryFromVal<Env, Val>`
on each packet decodes the underlying type. The SDK tries that conversion
only when the value is read. In the example's `slot` method, an absent
index returns `(true, None)`. Reading a Boolean as a number returns
`(false, None)`. The [tests](tests/typed/conversions/user/generic_codecs.rs)
also use two different const arguments and check that a specialized
implementation for one payload cannot silently apply to another.

`markers` in the same example passes `Result<u32, ConversionError>` to
a generic helper. On failure, the pattern `Err(e)` binds the error for
that arm. After the match, `e` refers to the original environment again.
The marker can travel through a private record. Convert it to an SDK
error before exposing its code. The public `Report` record uses a
type alias for `<Option<u32> as UnwrapOptimized>::Output`, so a client
that declares the field as `u32` reads the same value.

When a key has guest conversion code, a storage write evaluates the key
and value expressions before converting them in order. A missing key
skips the decoder. A present entry containing `Void` can decode to
`Some(None)`. Tuple fields convert from left to right, stopping at the
first failure. A stored vector or map checks its object tag first and
decodes members on access. The [paired guest](tests/host/tests/values/wire/private_inputs.rs)
counts conversion calls in storage so these distinctions are observable.
A leading `None` can take its payload type from a later branch.
For example, `let selected = if missing { None } else { Some(Quantity(units)) };`
keeps the constructor inside its branch. Use an annotation when every
returning arm is `None`.

#### Inspect a generated request before sending it

An argument builder returns a tuple of shared references. A wallet can
read the expiration ledger of an approval without invoking the token.
A reader can also name the SDK's exact error type when decoding a word.

```rust
#![no_std]
use soroban_sdk::{contract, contractimpl, token::TokenArgs, Address, Env, IntoVal, TryFromVal, Val};

#[contract]
pub struct Review;

#[contractimpl]
impl Review {
    pub fn deadline(owner: Address, spender: Address, amount: i128, end: u32) -> u32
        reads {} ensures { result == end }
    {
        let approval = TokenArgs::approve(&owner, &spender, &amount, &end);
        *approval.3
    }

    pub fn tagged(e: Env, end: u32) -> bool
        reads {} ensures { result }
    {
        let word: Val = end.into_val(&e);
        let checked: Result<u32, <u32 as TryFromVal<Env, Val>>::Error> =
            u32::try_from_val(&e, &word);
        checked.unwrap() == end
    }
}
```

[Projection tests](tests/typed/conversions/projections.rs) check the source,
target and error types in local annotations, type aliases and private
helper signatures. A generic helper can use `T::Error` or `T::Output`
when its bounds identify a single implementation. For example,
`T: UnwrapInfallible<Output = u32>` accepts a private
`Result<u32, Infallible>` and keeps its success tag until the unwrap.
Use a named alias in an exported
signature, where the pinned SDK macro rejects qualified type paths.
The [argument tests](tests/sdk_syntax/client_extensions.rs)
also copy the tuple and bind individual fields. The same tuple can still
be passed to `into_val` to build a `Vec<Val>`.

#### Implement an SDK trait on a private type

Use the [codec and event guest](tests/host/tests/values/wire/extension_methods.rs)
when an existing wire format has its own prefix or error codes. A private
`FromXdr` selects its own `Error`. The matching `ToXdr` supplies the bytes.
A borrowed value can invoke a by-value codec through a copy only when
its type and fields support copying. The check includes fields of unused
variants. A boxed value, for instance, needs an owned receiver.
Avoid adding an overlapping implementation where an SDK blanket conversion
already supplies the method. A manual `Event` supplies `topics` and `data`.
Its default `publish` requires `SpecShakingMarker`. Calling
`events().publish_event` reads the parts directly, even with a custom
`publish` method.

For [constructor arguments and older events](tests/host/tests/values/wire/argument_markers.rs),
implement `IntoVal<Env, Vec<Val>>` and opt in to `ConstructorArgs` or
`Topics` separately. The example passes two words to a child and records
the generation seen during argument conversion. It also shows the
`Output` of a private unwrap trait and a static message passed to
`expect_optimized`.

#### Use SDK value wrappers

An SDK wrapper with a serialized byte representation can yield `Bytes`,
the corresponding `BytesN<N>` or a local byte array. For example,
`let bytes: BytesN<48> = point.into_val(&e);` selects the documented
width of a `Bls12381Fp`. An incorrect width is rejected. `From::from`
and `.into()` use the implemented destinations for each type. SDK
scalar wrappers accept `U256` through `From`. These conversions leave
validation and arithmetic to the same underlying SDK and host operations.

For SDK values with `Ord`, `a.min(b)` keeps `a` when the contents are
equal. `a.max(b)` keeps `b`. `value.clamp(low, high)` retains `value`
at an equal boundary and traps if the bounds are reversed. The
[routing comparison](tests/parity/tests/routing.rs) uses `shallow_eq`
to check the chosen handles with equal byte contents. No storage or
authorization is involved.

For a [private array of arguments](tests/parity/extensions/contract.rt)
the SDK accepts tuples of one through thirteen items.

```rust
let words: [Val; 3] = (price, live).into_val(&e);
let pair: (u32, bool) = FromVal::from_val(&e, &words);
```

`word_prefix(70, true)` returns `(70, true, true)`. The last word is
`Void`. A read ignores the extra word. A short array can trap when the
next field is reached, even with a fallible conversion. An earlier
malformed field returns its own error first. Use `[Val; 0]` with `()`.
These arrays remain private. Public tuple types are limited to 12 by
the SDK specification, including inside records and collections.

`row` decodes a tuple with a typed contract error directly or through
XDR. A known code 3 becomes a decoded `Err` in the first field.
An undeclared code 99 becomes an outer conversion failure carrying 99.
A failed field stops the conversion. The vector must have the exact
arity. A non-vector can return a conversion error. A vector with the
wrong number of elements traps during the host unpack, even through
`TryFromVal`. The proof checks this before it considers a recoverable
field error. Unknown nested unpacks have a separate completion condition.
Do not assume they always finish. `fetch_header` calls `env.invoke_contract::<[u8; 4]>`, then
interprets the four bytes in big-endian order. A different width or
tag aborts the call.

For primitive checks inside a contract, use `try_from` or `try_into`
and match failures before returning. The [order example](tests/parity/divisors/contract.rt)
narrows a price to `u16` and a lot count to `u8` and accepts only 0 or 1
for the rush flag. `order(25, 3, 1)` returns `Some(76)` and
`order(25, 256, 0)` returns `None`. The wire inputs remain `u32`.
[The guest compiler](tests/typed/conversions/probe.rs) checks which
conversions are available for the Wasm target. A Rust conversion error
has to be handled inside the contract.

The [extensions contract](tests/parity/extensions/contract.rt) uses SDK
traits directly. For example, `u32::try_from_val(&env, &raw).ok()`
returns `Some(7)` on a `u32` seven and `None` on an `i32` seven. Give
`raw.try_into_val(&env)` a target such as `Result<u32, ConversionError>`.
The compiler keeps the result local. `u32::from_val(&env, &raw)` and
`unwrap_optimized()` abort on the wrong type. `expect_optimized` accepts a
static string. The guest evaluates the receiver before the message, even
when the release build omits the text. A vector conversion checks its
handle. It validates the
element during access, so `xs.try_iter().unwrapped().take(0).sum::<u32>()`
returns zero even if the first item has the wrong type.

In [the compatibility guest](tests/parity/compat/lib.rs), `view` reads
one item from an SDK `Vec<Val>` without checking the others.

```rust
use soroban_sdk::unwrap::{UnwrapInfallible, UnwrapOptimized};

let xs = Vec::<u32>::try_from_val(&e, &&raw).unwrap_infallible();
let item = UnwrapOptimized::expect_optimized(xs.get(i), "missing");
let incremented = UnwrapOptimized::unwrap_optimized(item.checked_add(1));
```

`unwrap_infallible` requires `Result<T, core::convert::Infallible>`.
The shared vector conversion has that error type. Converting an
arbitrary `Val` to a number can fail, even when a test uses a valid
number. The full example also increments a local index in the message
expression. `view([true, 7u32], 1)` returns `(7, 8, 2)`. Index 0 has the
wrong type and index 2 is missing. Both trap, as does incrementing
`u32::MAX`. None of these operations writes to storage or requests
authorization. Dot and trait calls have the same guest interface.

Use a qualified SDK trait call to state the source and destination in
the expression. The [literals guest](tests/parity/literals/contract.rt)
decodes an `Update` containing an `Offer`, then rebuilds its wire value.
The caller sees only the declared fields of the nested record.

```rust
let item = <Update as TryFromVal<Env, Val>>::try_from_val(&e, &raw).ok()?;
let encoded = <Update as IntoVal<Env, Val>>::into_val(&item, &e);
let copy = <Update as FromVal<Env, Val>>::from_val(&e, &encoded);
<Update as TryIntoVal<Env, Val>>::try_into_val(&copy, &e).ok()
```

Here a wrong tag or a missing final field returns `None`. An unknown
variant symbol still aborts inside the SDK's symbol lookup. For a
partially qualified call, the result annotation can fix the destination,
as in `let n: u32 = FromVal::<Env, Val>::from_val(&e, &raw);`.
An explicit source must match the borrowed value, including the width
of `BytesN<N>`. For example, use `<Val as FromVal<Env, BytesN<4>>>`
with a four-byte buffer. Use `BytesN::<4>::try_from(&bytes)` to check
the size of a variable-length `Bytes`. Encoding a Rust byte array,
byte slice, `&str` or tuple with `try_into_val` uses `Result<Val, Error>`.

To construct a dynamic argument list, convert a tuple of up to 13
fields to `Vec<Val>`. Each field uses its own SDK conversion. For
example, this passes a four-byte word, a two-byte window, a string
and a number, in order.

```rust
let data = n.to_be_bytes();
let label: &str = "é";
let args: Vec<Val> = (data, &data[..2], label, n).into_val(&e);
```

The [host comparison](tests/host/tests/values/tuple_args.rs) checks a
literal and a saved tuple against independently encoded arguments.
The fields evaluate once, from left to right, before conversion.
A nonempty tuple converted to `Val` has the same vector encoding.
The empty tuple gives `Void` as a `Val` and an empty argument list
as a `Vec<Val>`. Keep the local arrays and views out of public signatures.

The [routing contract](tests/parity/routing/contract.rt) shows where
ordinary Rust conversions suffice. `MuxedAddress::from(&base)` and
`let to: MuxedAddress = base.into();` preserve an ordinary address with
no ID. `MuxedAddress::from(&to)` preserves an existing ID, including zero.
Use `to.address()` to get the base address. Neither direction has a direct
`IntoVal` conversion between these two SDK types. To reject a multiplexed
destination, check `Address::try_from_val(&env, &to.to_val())`.
`Val::from` accepts an owned SDK `Vec`, `Map`, `Bytes`, `BytesN` or `String`.
Use `map.to_val()` to keep the map. `Val::from(&map)` has no SDK implementation.
For a shared byte view of a `BytesN<N>`, use `let b: &Bytes = fixed.as_ref();`
or import `core::borrow::Borrow` and use `let b: &Bytes = fixed.borrow();`.

The same guest's `normalize` method distinguishes a decoded SDK `Error`
from the unit marker `ConversionError`. For `Error::from_contract_error(99)`
encoded as a `Val`, it returns `true`, the original word and the SDK
`Value/UnexpectedType` error. A boolean produces `false` and that type
error twice. Converting to the marker discards the original code. The
example writes through `*copy.as_mut()` on a local `Val` and through
`*decoded.as_mut()` on an `Error` only with an error-tagged replacement.
It cannot use a general word to forge a typed error.

`snapshot` copies a `Timepoint`, `Duration`, `I256` and `U256` from
references. For example, `Timepoint::from(&at)` preserves the timestamp,
including an object-backed `u64::MAX`. [Both checks](tests/parity/tests/routing.rs)
are local and require no caller authorization or ledger writes.

To inspect a `Vec<Val>`, borrow it when requesting a typed view. Both
vector views reuse the same host object. A wrong element type surfaces
when the contract reads that element.

```rust
use core::convert::Infallible;
let typed: Result<Vec<u32>, Infallible> = Vec::<u32>::try_from_val(&e, &&raw);
let items = typed.unwrap();
let first = items.try_first();
let words: Result<Vec<Val>, Infallible> = items.try_into_val(&e);
let encoded: Result<Val, Infallible> = map.try_into_val(&e);
```

An annotation can also fill in a bare `Vec`, `Map` or `BytesN` owner,
as in `let items: Vec<u32> = Vec::from_val(&e, &&raw);`. Explicit type
arguments and widths must agree with the target.

The [conversion proofs](tests/sdk_syntax/handle_conversions.rs) track a
`BytesN<4>` encoded as a `Val` and recovered through `try_from_val`.
The successful payload retains the original bytes. A three-byte buffer
selects the fallback, and a symbol fails the tag check. For an arbitrary
input `Val`, a claim of unconditional success or failure has a counterexample.

The SDK has no direct `IntoVal` from `Vec<u32>` to `Vec<i32>` or from
one map type to another. Use an explicit wire value, for example
`Map::<u32, i32>::from_val(&e, &map.to_val())`. The view leaves stored
tags intact, so use `try_get` when the value type may differ.

To read a price that may be a contract error, preserve both results.

```rust
type Quote = Result<u32, PriceError>;
let decoded: Result<Quote, Error> = raw.try_into_val(&e);
```

In [`quote`](tests/parity/extensions/contract.rt), the number `3u32`
produces `Ok(Ok(3))`. The contract error with code `3` produces
`Ok(Err(PriceError::TooLarge))`. An undeclared code returns the original
SDK error in the outer `Err`. A different value type can produce
`Value/UnexpectedType`. The same distinction applies when popping a
`Vec<Quote>`. A decoded error removes the first entry, while a conversion
failure leaves the entry there. For `Map<u32, Option<Quote>>`,
`listed` reports a missing key separately from a present void value.

When converting `Val` to `i64`, `u64`, `i128` or `u128`, handle
`soroban_sdk::Error` on failure. The SDK accepts the corresponding
small and object forms. A `u32` word with the same numeric value
still fails with `Value/UnexpectedType`. These local conversions
do not modify storage or authorize an operation.

A local `[u8; N]` converts to `BytesN<N>`, `Bytes` or `Val`. A borrowed
`&[u8]` converts to `Bytes` or a byte-valued `Val` with its actual length.
A Rust `&str` converts to SDK `String` or a string-valued `Val`. Choose
`Bytes` explicitly to keep the UTF-8 bytes. In [the paired guest](tests/parity/extensions/lib.rs),
`labels()` returns `"crème"`, six UTF-8 bytes and the same SDK string as
a `Val`. These conversions leave the public ABI and storage unchanged.

Borrowed input values can also be optional. The [encoding example](tests/host/tests/values/optional_inputs/guest.rs)
converts `Option<&str>` and `Option<&[u8]>` into `Val` and XDR. `None`
encodes as `Void`. An empty present value keeps its string or bytes tag.
The fallible conversion has type `Result<Val, Error>`. Tuple fields keep
their own types, including the distinction between `i32` and `u32`.
Use the owned `String` and `Bytes` types to decode an SDK response or
declare an exported signature.

`String::from_bytes(&e, data)` accepts a borrowed byte slice, including
a checked window of an array. It copies the original octets. In the
[values example](tests/parity/values/lib.rs), the local `&[u8]` contains
`b"\xff\0"` and `text` returns those two octets in its second SDK String.
If you require valid Rust text, check `core::str::from_utf8` before
construction. Neither operation needs authorization or a ledger entry.

```rust
let label: Symbol = "transfer_1".into_val(&env);
let provided = Symbol::try_from_val(&env, &raw).ok();
```

In [`as_symbol`](tests/parity/extensions/lib.rs), a symbol-valued `raw`
returns `Some`. An SDK `String` with the same spelling returns `None`.
A borrowed Rust `&str` constructs a symbol from zero to 32 ASCII letters,
digits or underscores. A local, a slice or validated bytes work too.

```rust
// code: BytesN<4>
let bytes = code.to_array();
let text = core::str::from_utf8(&bytes).unwrap();
let ticket = Symbol::new(&env, text);
```

For `K_42` the [ticket example](tests/parity/extensions/contract.rt)
returns the symbol `K_42`. Invalid UTF-8 fails at `unwrap`. Valid text
with a hyphen or a non-ASCII letter fails during symbol construction.
`Symbol::try_from_val(&env, &text).ok()` cannot recover from that
`Value/InvalidInput` host error. A malformed literal passed directly
to `Symbol::new` or `symbol_short!` receives a compile-time diagnostic.

Use `symbol_short!("K_42")` for a fixed short symbol. Older code can
also call `Symbol::short(text)`. This constructor accepts zero to nine
ASCII letters, digits or underscores. It never allocates a long symbol.
A bad constant initializer fails to compile. The runtime form traps if
the executed path passes invalid text. For example, in the
[compatibility guest](tests/parity/compat/contract.rt), `short_prefix(9)`
returns `A_0zBC789`. Passing 10 traps, while `Symbol::new` can represent
the entire ten-byte name. Neither method touches storage or requires
authorization.

To verify `short_code`, the solver must first find a successful execution.
A small integer such as `1u32` has zero bytes in its four-byte encoding.
The verifier also tries a printable word (`0000`) for this existence
check. The separate query for a violation still covers every possible
argument. An existing counterexample that satisfies the preferences for
a successful call and empty storage can be displayed directly.

The companion `prefix` example takes the first `n` bytes of a fixed
ASCII name. The empty prefix through nine characters use an immediate
value. Ten through 32 use a host object. A 33-byte prefix fails even
when each character is valid. Neither method reads storage or requires
a signer. Comparing symbols checks their text. Guest handles for long
symbols are transient and cannot be used as permanent identifiers.

In [`approval_tag`](tests/parity/extensions/contract.rt), a flag selects
between `authorize` and the invalid text `-authorize`. The rules require
the malformed branch to trap. Every successful call must return the exact
nine-byte symbol and `false` for `is_object()`. The
[regression tests](tests/sdk_syntax/symbol_conversions.rs) check that the
rejected text cannot change the inferred length or the returned tag.

Use `==` to compare symbol text. `Val::shallow_eq` compares the actual
words in the guest. A direct clone keeps the word of a long symbol.

```rust
let label = Symbol::new(&env, "authorized");
let copy = label.clone();
let same_word = label.to_val().shallow_eq(&copy.to_val());
```

The verifier can prove `same_word` across direct copies and selections.
Constructing `"authorized"` twice gives equal text but no guarantee about
the two handles. Fetching a stored symbol or reading it back from a vector
can give the guest a new handle. Even when the length still determines the
object tag, the verifier leaves that handle unspecified.

```rust
let fixed = BytesN::<4>::from_val(&env, &word.to_be_bytes());
let copy: [u8; 4] = FromVal::from_val(&env, &fixed);
let checked: Result<[u8; 4], Error> = raw.try_into_val(&env);
```

For `word = 0x01020380` the copy is `[1, 2, 3, 128]`. The width of a
`BytesN` and the fixed array must agree. Reading an arbitrary `Val` into
a fixed array checks both tag and length. Handle `soroban_sdk::Error`
for that conversion. The same conversion from an already typed `BytesN`
uses `ConversionError`. To require success, use `<[u8; 4]>::from_val(&env, &raw)`.

The standard Rust conversions on SDK byte objects have different
failure types. To decode a four-byte network field, use

```rust
let fixed = BytesN::<4>::try_from(&data);
let raw: Result<[u8; 4], ConversionError> = data.try_into();
```

Both conversions require exactly four bytes and return `ConversionError`
on a different length. The [fixed guest](tests/parity/fixed/contract.rt)
returns `(Some(bytes), Some(258))` for `header` on `00 00 01 02` and
`(None, None)` for three or five bytes. Its `checked` method unwraps
the result and traps on either wrong length. Convert a known `BytesN<4>`
with `<[u8; 4]>::from(&fixed)` or `Bytes::from(&fixed)`. The Rust
array stays local. These examples neither access storage nor require
authorization.

For a declared `#[contracterror]` use `PriceError::try_from(&raw)` for
an SDK `Error`. Only the correct category and a declared code match.
In [`contract_error`](tests/parity/extensions/lib.rs), `TooLarge` has
code 3. A storage error with code 3 fails and keeps its original type.
`InvokeError::from(raw)` keeps any contract code, including an unknown
one, and maps other categories to `Abort`. Converting a known case back
with `Error::from(&known)` reproduces the original contract error.

For built-in errors, `err.is_type(ScErrorType::Value)` identifies the
category. Check `err.is_code(ScErrorCode::UnexpectedSize)` to distinguish
a size mismatch from `UnexpectedType`. `get_code()` returns the 32-bit
code. `Error::from_contract_error(code)` accepts the full `u32` range.
`Error::from_type_and_code` takes named XDR variants. `Error::from_scerror`
also accepts a constructed `ScError::Contract(code)` or a built-in variant
such as `ScError::Storage(ScErrorCode::MissingValue)`. Use `#[contracterror]`
for named public application errors. An error reaching the host as the
result of a call can abort that call and roll back its writes.

Serialize with `n.to_xdr(&env)` or `ToXdr::to_xdr(n, &env)`. You can
also write `u32::to_xdr(n, &env)` or `<u32 as ToXdr>::to_xdr(n, &env)`
when `n` is a `u32`. The method takes the input by value. For `7u32`
the result is eight bytes, the big-endian type tag 3 followed by 7.
`u32::from_xdr(&env, &bytes)` returns a local result on valid XDR. A
different encoded type gives a conversion error. Malformed XDR traps
in the host. These expressions write no storage. The proof checker
does not implement a general XDR parser.

For a typed scalar you just encoded, the verifier can preserve its value
through an unchanged buffer and a full-width slice. The
[paired Rust source](tests/parity/xdrparts/lib.rs) has the same body as
the [annotated version](tests/parity/xdrparts/contract.rt). For example, the
following Rattle precondition requires the local guards to pass over the
entire `u32` range. The function stores nothing and requires no signature.

```rust
pub fn round_trip(e: Env, n: u32) -> u32
    requires { true }
    reads {}
    ensures { result == n }
{
    let b = n.to_xdr(&e);
    assert!(b.len() == 8);
    assert!(b.get_unchecked(3) == 3u8);
    assert!(b.get_unchecked(7) == n as u8);
    assert!(i32::from_xdr(&e, &b).is_err());
    u32::from_xdr(&e, &b).unwrap()
}
```

Import `soroban_sdk::xdr::{ToXdr, FromXdr}`. The [scalar checks](tests/sdk_syntax/scalar_xdr.rs)
also cover booleans, signed and unsigned 32-, 64-, 128- and 256-bit integers,
timepoints and durations. They assume the host follows the SDK's XDR
rules. An edited or partial buffer loses that guarantee. Equal contents
do not imply equal transient object handles.

The [packet example](tests/parity/xdrparts/contract.rt) uses the same
`IntoVal` conversion as the SDK before serialization. `pack_code(0x436f6465, true)`
returns the XDR for four bytes spelling `Code`, the last three bytes,
the string `Code` and `Void`. Pass the first packet to
`<[u8; 4]>::from_xdr(&e, &packet)` to recover the four bytes. Passing
the string instead returns a conversion error. The public interface
uses SDK `Bytes` for each packet. The decoded array stays local.

`Gen`, `GenLen`, `GenRange`, `Fill`, `Shuffle` and `ToShuffled` use the
same host stream as `env.prng()`. `GenRange::gen_range(&env.prng(), 2..=20)`
can return either endpoint. Annotate the result as `u64`. The SDK's seven
serialized-size constants in `crypto::bls12_381` and `crypto::bn254`
work in expressions and fixed byte lengths. See [the builders fixture](tests/parity/builders/contract.rt).

### Call SDK methods through the type

Rust accepts both a method call and the corresponding associated function
with an explicit receiver. In the [compatibility guest](tests/parity/compat/lib.rs),
`xs.push_back(n)` and `Vec::push_back(&mut xs, n)` operate on the same
mutable vector. A shared receiver suffices for `Vec::last(&xs)`.

```rust
let mut xs = Vec::<u32>::from_array::<2>(&e, [3u32, n]);
Vec::<u32>::push_back(&mut xs, n.wrapping_add(1));
let key = Vec::iter(&xs).next().unwrap();
let mut index: Map<u32, u32> = Map::new(&e);
Map::set(&mut index, key, Vec::last(&xs).unwrap());
let saved = Map::<u32, u32>::get(&index, key).unwrap();
```

With `n = 99` this saves 100 under key 3. The full `qualified` method
also checks a raw word and returns the ledger sequence. With a `Void`
word at ledger 100 the result is `(100, 2, true, 100)`. The collection
is local. It needs no authorization and creates no ledger entries.
The [value method checks](tests/sdk_syntax/services/values.rs) cover
276 methods and the [service and client checks](tests/sdk_syntax/services/qualified/matrix.rs)
cover 188. All 464 compare direct Wasm for both spellings, require
a different module when the call is removed and reject a wrong receiver.
Seven of these methods are deprecated. Use an explicit owner when type
inference would be ambiguous.

Here `u32` selects the element type. The second parameter `2` is the
array length. `Map::from_array::<3>` takes three pairs by value.
`Bytes::from_array::<2>` borrows a two-byte array. A mismatched length
fails compilation. Local aliases and `<Vec<u32>>::new(&e)` use the same
construction path. In `Vec::from_iter::<[u32; 2]>(&e, [3, 9])` the method
parameter describes the source iterator input. When its type is inferred,
use `Vec::from_iter(&e, items)`. These operations build local objects
without storing them. See [constructor checks](tests/sdk_syntax/services/constructors.rs).

For an environment argument `e: &Env` use `Env::current_contract_address(e)`.
For `e: Env` pass `&e`. The [cross-contract guest](tests/parity/cross/lib.rs)
uses this form for typed invocations. The same authorization, effects and
result conversions apply as for a call through `e`.

### Constrain the arguments of a service call

Prefer a [declared event](tests/parity/access/lib.rs) for new contracts.
`e.events().publish_event::<Accepted>(&Accepted { owner, units })`
borrows the event. In `store` the owner authorizes the update, the
instance counter changes and a single event records the accepted units.
A different event type fails even if its fields have the same layout.

When porting a guest with `Events::publish`, specify the topic type
first and data second. An underscore leaves the type to inference.

```rust
e.events().publish::<Vec<Val>, _>(topics, value);
e.events().publish::<(&str,), &[u8]>(("kind",), b"kind");
```

The [replay example](tests/parity/compat/lib.rs) emits the supplied pair
followed by a String topic and Bytes data. Their bytes happen to be equal.
The SDK tags distinguish them. This method returns `()` without storage
or authorization. The [argument tests](tests/sdk_syntax/services/arguments.rs)
check tuple lengths, borrowed inputs, unsuffixed numbers and evaluation
order. A type argument fixes the input before the conversion to `Val`.
Passing an integer to a parameter explicitly declared as `Val` requires
a conversion such as `n.into_val(&e)`.

### Bind SDK services and draw within open bounds

The [seeded guest](tests/host/tests/values/wire/prng_local.rs) implements
the SDK's generator and shuffle traits for private types. Compare the
last draw as well as the returned cards. A change to the number or order
of draws can change what the next caller receives. The fixed seed here
makes an offline comparison reproducible.

A private `GenRange` implementation receives `impl RangeBounds<Self::RangeBound>`.
For fixed-width integer bounds, inspect `start_bound()` and `end_bound()`
by reference. Use `.cloned()` to keep a bound after forwarding the range
by value. The [range tests](tests/sdk_syntax/prng_local.rs) include an
unbounded endpoint, an exhausted inclusive range and a rejected read
after a move. A consumed inclusive end becomes exclusive. In the
[forwarding example](tests/sdk_syntax/range_boundaries.rs), a helper
uses the end of `5..=5` as a new lower bound and then as a new upper
bound. Both ranges contain 5 until the original iterator advances.
After its single item is consumed, both exclude 5. Inspecting a bound
or calling `contains` performs no random draw.

The guest's `generic` method instantiates `Sample<u64>` with an associated
length of 43. Its second sample reads a lower bound of 17. The first
returned word must be 60. The remaining words check each draw, including
one taken through a private `Wrapper<T>` with a `T: Gen` bound. A generic
helper can constrain an associated type, for example
`T: GenLen<Len = u32>` for variable-length bytes.

The [ticket example](tests/parity/random/lib.rs) accepts two bounds.
Its caller supplies a key and an interval with at least one interior value.

```rust
use core::ops::Bound::Excluded;
use soroban_sdk::ledger::Ledger;
use soroban_sdk::prng::{GenRange, Prng};
use soroban_sdk::storage::{Persistent, Storage};
use soroban_sdk::Env;

let rng: Prng = Env::prng(&e);
let clock: Ledger = e.ledger();
let store: Storage = Env::storage(&e);
let tickets: &Persistent = &Storage::persistent(&store);
let draw = <u64 as GenRange>::gen_range(&rng, (Excluded(lo), Excluded(hi)));
Persistent::set(tickets, &key, &draw);
(draw, Ledger::sequence(&clock))
```

For `lo = 5` and `hi = 7` the stored value is 6. At ledger 100 the
result is `(6, 100)`. An empty interval traps before storage changes.
There is no authorization check in this demonstration. The proof covers
the range and the persistent write. It makes no statistical claim.
Immutable service locals and shared references are local to the guest.
Do not put a service handle in the public interface. Use known `u64`
endpoints for a named range or write the `Bound` pair inline.

### Fill a local byte buffer

Use a fixed array for a new draw and a mutable slice to change only
the middle of an existing buffer. Keep the array local and convert it
to `BytesN` at the contract boundary.

```rust
let rng = env.prng();
let mut ticket: [u8; 8] = rng.gen();
ticket[0] = 1;
ticket[7] = 2;
rng.fill(&mut ticket[1..7]);
BytesN::from_array(&env, &ticket)
```

The second call requests six bytes. It preserves the version byte at
index 0 and the final byte at index 7. A reversed or out-of-bounds
range traps before the draw. With `use soroban_sdk::prng::{Fill, Gen};`
you can also call `Gen::gen(&rng)` and `Fill::fill(&mut ticket, &rng)`.
The [random fixture](tests/parity/random/contract.rt) uses a seed to
make these stream comparisons reproducible.

## Contract clients

To inspect an address, use `address.executable()`. The
[routing contract](tests/parity/routing/contract.rt) returns
`Option<Executable>`. An absent address gives `None`. The `category`
example maps `Wasm(hash)` to 1, `StellarAsset` to 2 and `Account` to 3
without changing the ledger. Use `ContractExecutable` when choosing
code for deployment. The two enums have different fields and purposes.

A generated client has a public `address` and `env`.
[The relay](tests/parity/clients/contract.rt) uses `client.address.require_auth()`
to check the target, reads the ledger height with `client.env.ledger()`
and stores it in the calling contract's instance under the target
address. At height 100 a signed `remember(target)` returns 100. Missing
authorization aborts the write. Reading either field makes no call
to the target. Constructing a temporary client still evaluates the
address argument once.

Use `let mut client = ScoreClient::new(&e, &from)` to retarget a later
call with `client.address = to`. In `route` the saved original address
is unchanged, while the call and its `calls` clause use `to`. This
updates a local, leaves both contracts' identities intact and supplies
no authorization on its own.

### Call a generated client by name

```rust
type Reader<'a> = ScoreClient<'a>;
let client: Reader<'_> = ScoreClient::new(&e, &target);
let reply = Reader::try_attempt(&client, &yes);
```

The [relay](tests/parity/clients/lib.rs) accepts a borrowed client
of the matching type. A receiver may be a local alias or a temporary.
It runs once before the arguments, in source order. In the
[paired test](tests/parity/tests/clients.rs), `qualified(target, true, 42)`
returns `(15, 13, 1234)`. The final number records evaluation order.
A failed remote call rolls back its own writes. Local client handles
and their lifetimes have no public spec or storage representation.
A generated `new` or `try_` name must not collide with another method.

A method body in a client declaration still produces a remote call.
In the [schema guest](tests/parity/schemas/lib.rs) the local default
returns 99. `remote_price(target, u64::MAX)` invokes the arithmetic
contract and returns `u32::MAX`. The example also uses a module-qualified
schema owner with `#[contractspecfn(name = "bidding::PriceSpec", export = false)]`.
Run `SDK_TOOLCHAIN=1.96.0 make test-parity` for both comparisons.

### Extend a client across traits

Declare each generated type once. A second trait can add methods to
that same client and argument builder. The [Rust relay](tests/parity/clients/lib.rs)
defines `cached` on `ScoreClient`, then adds `attempt` and its fallible
form in the same module.

```rust
#[contractargs(name = "ScoreArgs", impl_only = true)]
#[contractclient(name = "ScoreClient", impl_only = true)]
pub trait Scores {
    fn attempt(e: Env, yes: bool) -> Result<u32, Status>;
}
```

Use the generated type's local name, including an imported alias. Each
extension needs an existing type of the same kind. The compiler rejects
duplicate methods and collisions with `new` or a generated `try_*` method.
The optional leading `Env` or `&Env` stays out of the argument tuple.
`ScoreArgs::attempt(&yes)` yields `(&yes,)` without making a call.

In [`checkpoint`](tests/parity/clients/contract.rt), `try_attempt` handles
`Status::Paused` and `cached` reads from the same target. The proof checks
the calls and ties the second result to `response(1)`. The
[paired host test](tests/parity/tests/clients.rs) also checks the remote
state. A paused attempt on fresh state returns `(0, 41)` with fallback 41.
A successful attempt returns `(15, 13)`. A later pause returns `(0, 13)`
and leaves the previous writes intact.

### Import a local contract

Start with the [Rust rate client](tests/parity/files/lib.rs). Use
`soroban_sdk::contractimport!(file = "rates.wasm", sha256 = "…")` inside
a module to get `Contract`, `Client`, `Args`, interface types and `WASM`. Use
`contractfile!` for just the bytes. Both accept a lowercase SHA-256
digest. `contractfile!` requires one. Supply a full digest as in the
[annotated fixture](tests/parity/files/contract.rt).

```sh
rattle-soroban build compiler/tests/parity/files/contract.rt
```

The [local host test](tests/parity/files/) expects `lookup(target, 8)`
to return a quote with fields `local = 8` and `remote = 13`. The proof
ties the return to the declared external call. It does not verify the
remote implementation. Importing a contract neither deploys it nor
changes storage. Review interface and key changes separately on upgrade.

Paths must be literal and relative to the [selected package](README.md#migrate-rust-source).
Symlinks and paths outside the workspace are rejected. Each core Wasm
file may occupy at most 1 MiB and a source can include up to 4 MiB in
total, counting repeated uses. Execution is still subject to host module
and budget limits. Code generation requires a supported contract spec.
The client excludes reserved callbacks. Use `Args` for constructor tuples.

#### Implement the imported trait

`#[contractimpl] impl rates::Contract for Desk` implements the imported
API. The generated trait takes `Env` first on **every** method, even if
the original developer wrote `fn quote(n: u32) -> Quote`. Implement that
method as `fn quote(_env: Env, n: u32) -> rates::Quote`. Clients still
send one argument with `rates::Client::new(&env, &desk).quote(&n)`.
See the [complete implementation](tests/host/tests/qualified_names/desk.rs)
and the [SDK comparison](tests/host/tests/qualified_names.rs).

#### Resolve imported names

SDK 30 specifications can contain full Rust paths. Read the generated
`// SDK path` and `// SDK collision` comments before using the types.
Simple names and SDK names have priority. Among paths ending in the
same name, the first in byte order keeps that name if it is free.
The others take numbered suffixes starting at 2, skipping names already
in use. An initial `::` makes no difference to a lookup.

For example, [this order book](tests/interfaces/market.rs) defines
`ask::Quote`, `::bid::Quote` and `aux::Quote2`. The resulting names are
`Quote`, `Quote3` and `Quote2`. Every use follows the same mapping,
including nested collections, union cases and event data. Importing a
duplicate or missing qualified name fails. `contractimport!` also reserves
`Contract`, `Args`, `Client` and `WASM` for the generated items.

#### Build arguments

A trait with `#[contractargs(name = "OrderArgs")]` produces typed argument
tuples. For `fn reserve(e: Env, n: u32, fast: bool)`, use
`OrderArgs::reserve(&n, &fast)`. Converting the result to `Vec<Val>`
yields `[n, fast]`. This does not invoke another contract. An empty list
becomes `()`. The attribute can share a trait with `contractclient`.
The contract and `contracttrait` macros also supply the usual `NameArgs`
and `NameClient` prefixes. Generic helpers can bound argument packs with
`ConstructorArgs` or `Topics`. The compiler checks static method signatures
for `token::TokenInterface` and `token::StellarAssetInterface`. See the
[credits demo](../examples/credits/) for balances, allowances and events.

The separate `soroban-token-sdk` crate supplies token metadata and standard
event shapes. The [Rust guest](tests/parity/token_tools/lib.rs) and
[Rattle guest](tests/parity/token_tools/contract.rt) show all seven event
forms. `TokenUtils::new(&e).metadata()` or `Metadata::new(&e)` gives access
to `get_metadata` and `set_metadata`. The key is the instance symbol
`METADATA`. The stored map contains `decimal`, `name` and `symbol`.
Include that key in the relevant Rattle read and write clauses.
`details()` initially returns `("Carbon Units", "UNIT", 6)`.
`format(6, 2)` returns 2 and preserves the texts. A stale old scale or
a new scale above 18 is rejected. The fixture only tests wire formats.
It has no issuer policy or balances. A deployed token needs its own
authorization checks. A change in decimal places changes how a client
displays existing amounts.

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

You can [name a reply](verification.md#name-a-quote) in a `calls` list.
Refer to an earlier `quote: token::balance(asset, owner)` with
`response(quote)`. The same availability checks apply to positional replies.
A later call still uses `response(1)` when the first is skipped. A `calls`
or `emits` condition can depend on an earlier response or on `result`. The
verifier checks whether the call actually ran on each path that reads its
response. Reading an absent response fails verification, even if the
expression would otherwise be true.

Use `token::TokenClient::new(&env, &asset)` for token methods and
`token::StellarAssetClient::new(&env, &asset)` for issuer operations.
The deprecated `token::Client` spelling still selects the ordinary token
client. Move any issuer calls on that alias to `StellarAssetClient`.
Write `impl token::TokenInterface for Credits` in new code. Older
`token::Interface` imports select the same trait and require the same
methods and signatures. Renaming the import leaves the exported ABI
and the implementation of each method unchanged.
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

### Timed token custody

[Timed pickup](../examples/pickup/) uses `TokenClient::transfer`
to deposit tokens under the sender's authorization. A conditional
`requires_auth` names the beneficiary before the deadline and the
sender from the cutoff onward. The `calls` rule fixes the token, caller
address, destination and amount. An outgoing transfer failure rolls
back the closed flag. Check the actual asset policy before adopting
this pattern.

### Nested call results

The [page gateway](tests/host/tests/fallible/page_gateway.rs) calls
`pages(key)` with `env.invoke_contract::<Vec<[u8; 4]>>(&to, &method, args)`.
The vector contains byte strings. Its first element `[0, 0, 0, 7]`
decodes to 7 with `u32::from_be_bytes`. The array is a local conversion.
The public return type of `first` remains `u32`.

Use explicit type arguments or supply a complete local result type.
For example, `type Page = Vec<[u8; 4]>;` works with
`let rows: Page = env.invoke_contract(&to, &method, args);`. For
`try_invoke_contract::<Page, InvokeError>` the corresponding annotation
is `Result<Result<Page, ConversionError>, Result<InvokeError, InvokeError>>`.
An underscore in either type argument needs enough information from
the annotation. The inner conversion error depends on the requested
type. A different error type cannot be substituted.

A reply with a different outer type yields `Ok(Err(_))` from
`try_invoke_contract`. A remote contract error yields `Err(Ok(_))`
when the chosen error type accepts the code. For a vector, decoding the
handle does not visit its elements. A vector containing a three-byte
element still has length one. Calling `try_get(0)` reveals the size
error. Use `Vec<Option<T>>` or `Map<u32, Option<T>>` to distinguish an
absent entry from a stored void. Existing collection encodings stay the same.

Given a client declaration that spells its return type `Result<T, E>`,
a normal call such as `client.attempt(&yes)` delivers `T`. A remote failure
propagates. The SDK 30.1.0 macro checks this spelling before Rust expands
aliases. With `type Reply = Result<u32, OldStatus>` and `-> Reply`,
the generated client keeps `Reply` as its success type and selects the
general SDK `Error` for invocation failures. In the [client comparison](tests/parity/tests/clients.rs),
contract code 4 yields `Err(Ok(_))` for the alias and
`Err(Err(InvokeError::Contract(4)))` for `-> Result<u32, OldStatus>`.
Changing the spelling can affect the client even when the contract
specification and stored values stay the same.
A generated `client.try_attempt(&yes)` or an explicit
`env.try_invoke_contract::<T, E>(&target, &method, args)` separates
the remote call from decoding its return value. Use `soroban_sdk::Error`
for a general error or your own `#[contracterror]` enum for `E`.
With `E = InvokeError` the SDK delivers both contract codes and aborts
in `Err(Ok(...))`. In [read_header](tests/parity/extensions/lib.rs),
`env.try_invoke_contract::<[u8; 4], InvokeError>` decodes four bytes
as a big-endian number. Bytes `01 02 03 80` give `(0, 16909184)`.
Three bytes and a wrong value type give `Ok(Err(error))` with
`Value/UnexpectedSize` and `Value/UnexpectedType` respectively. A
remote contract error 99 gives `(2, 99)`, an abort gives `(3, 0)`.
All non-contract failures in an `InvokeError` channel compare equal to
`InvokeError::Abort`. Choose `E = Error` to preserve the original category
and code. A declared enum accepts only its own contract codes.

On a dynamic call, `E = Val` preserves the remote error word in
`Err(Ok(word))`. `E = ConversionError` returns the SDK marker there and
`E = xdr::Error` gives `Unsupported`. These choices apply only to the
failure of the call. A successful call returning a word rejected by
`T::try_from_val` still produces `Ok(Err(...))`.
The example performs no local writes. Review the called contract's
effects when handling a decoding error.

A standalone named client trait can also select these local conversions.
For example, a private `Digit` with a `TryFromVal<Env, Val>` implementation
can appear in a client signature.

```rust
#[contractclient(name = "WordClient")]
trait WordReplies {
    fn large() -> Result<Digit, Val>;
}
```

`WordClient::new(&e, &to).try_large()` decodes a successful reply once.
A rejected digit produces `Ok(Err(error))`. A remote error produces
`Err(Ok(word))` without running the decoder. An ordinary `large()` call
traps on a rejected digit. The [paired guest](tests/host/tests/values/wire/private_inputs.rs)
also uses `ConversionError` and `xdr::Error` as the second type in a
literal `Result`. The decoder needs no encoder.

A private input needs `IntoVal<Env, Val>`. In the same guest, `mix`
receives a digit and an ordinary number. The caller computes both
arguments before encoding either one. The first conversion increments
a stored counter, so the later argument must see the old count. A failed
argument conversion aborts even a `try_mix` call. The `maybe_digit`
example accepts and returns `Option<Digit>`. Passing `None` runs neither
private conversion.

Keep these conversions in a standalone client and use wire types for
exported contract methods and address-first calls.

A `calls` rule must be pure. Describe the encoded argument independently,
since a handwritten `IntoVal` can have side effects. In the
[client proof](tests/sdk_syntax/client_results.rs) a second trait declares
the same method with a `Val` argument. The rule expects
`Wire::new(&e, &to).lookup(&n.to_val())` while the body calls
`client.lookup(&Code(n))`. Passing `Code(0)` instead breaks the proof.

The [byte client](tests/host/tests/fallible/byte_gateway.rs) calls a
service whose key is a `BytesN<4>` and whose reply is a `Val`.

```rust
#[contractclient(name = "Store")]
pub trait Lookup {
    fn read(e: Env, key: [u8; 4]) -> Result<[u8; 4], InvokeError>;
}
```

`Store::new(&e, &to).try_read(&key.to_be_bytes())` sends four bytes.
A three-byte reply yields `Ok(Err(error))` with `Value/UnexpectedSize`.
If the caller handles it, the service's write survives. An ordinary
`read` aborts on the same reply and rolls the write back.
The [host test](tests/host/tests/fallible.rs) compares both paths with
the SDK client. Use `[u8; N]` directly as an argument or successful
reply and spell out `Result<T, InvokeError>` for error classification.
In `grouped`, bytes also travel through an optional value, the success
arm of an input result, a tuple, a map and a vector. The service sees
`BytesN<4>` in those positions. Both clients preserve the difference
between a missing value and a returned four-byte zero.
These conversions are local to generated client methods. Keep `BytesN<N>`
and a declared contract error or SDK `Error` in public specifications
and use wire types with the address-first shorthand.

The [archive client](tests/host/tests/fallible/borrowed_gateway.rs)
declares `fn put(e: Env, label: &str, data: &[u8]) -> u32`. Its `window`
method sends the middle two bytes of a big-endian key and a UTF-8
substring. For `0x01020304` the callee sees the SDK string `"é✓"`
and bytes `02 03`. Pass a literal, a borrow or a named view.

The [optional client](tests/host/tests/fallible/optional_gateway.rs)
uses `Result<Option<[u8; 4]>, InvokeError>`. Its `checked` entry point
also shows how to do the same read with `try_invoke_contract`. A `Void`
reply gives `Ok(Ok(None))`. A three-byte reply gives `Ok(Err(_))`.
An error returned by the service takes the outer `Err` path.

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
Handle these nested results locally. Use `Err(_)` to ignore a conversion
failure or bind its [typed error](#prove-a-checked-read-from-an-sdk-collection).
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

For a specification with qualified names, `interface` and `client`
apply the [SDK path rules](#resolve-imported-names). With simple names,
an interface must [preserve exported type names](tests/interfaces.rs).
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
You can assign a new digest to a mutable local before a signature call.
Every write must supply another digest, including writes in branches.
Raw `BytesN<32>` supplied by a caller cannot stand in for
a trusted digest. The account callback may receive the host's `Hash<32>`.
Pass a trusted digest to a private helper as `Hash<32>` or `&Hash<32>`.
An explicitly typed local or a private helper returning `Hash<32>` needs
a trusted digest on every path. Use `to_bytes()` for the corresponding
`BytesN<32>`. This byte value cannot substitute for a hash in signature
methods. The original digest may still be used. See the [signature pair](tests/parity/signatures/contract.rt)
and [account comparisons](tests/parity/tests/stellar/account.rs).

The SDK also exposes [optional services](tests/parity/sdkextras/contract.rt).
For Rust, enable the corresponding feature in `Cargo.toml`. In `.rt`,
use the explicit SDK names.

* With `hazmat-address`, `address.to_payload()?` yields a local
  `AddressPayload`. Match `AccountIdPublicKeyEd25519(key)` or
  `ContractIdHash(hash)` to get the corresponding `BytesN<32>`.
  `AddressPayload::from_address(&address)?.to_address(&env)` returns
  the original address for both cases. `Address::from_payload` accepts
  a constructed variant. Store or return the resulting `Address`.
  A payload identifies an address. Call `require_auth()` separately
  when an operation needs the owner's authorization.
* With `hazmat-crypto`, `env.crypto_hazmat()` calls the host with a raw
  `BytesN<32>` for `secp256k1_recover` and `secp256r1_verify`. A successful
  verification returns `()` and an invalid signature traps. The caller
  is responsible for the source and meaning of those bytes. The
  `poseidon_permutation` and `poseidon2_permutation` adapters return
  the host's vector. No storage or authorization is implicit in these
  operations. Verification covers declared call arguments and outcomes
  under the host model.

The `bls12_381` and `bn254` services send operations to the standard
Soroban host. Select the corresponding SDK wrapper even if two wire types
share a length.

| Use | SDK forms | Contract example |
| --- | --- | --- |
| Encode points | `Bls12381G1Affine`, `Bls12381G2Affine`, `Bn254G1Affine`, `Bn254G2Affine` | [Point parameters and byte views](tests/parity/representations/contract.rt) |
| Decode field values | `Bls12381Fp`, `Bls12381Fp2` and `Bn254Fp` validate canonical fixed-width encodings | [Conversion and mapping](tests/parity/groups/contract.rt) |
| Decode scalars | `Bls12381Fr` and `Bn254Fr` accept `from_u256` or `from_bytes` and reduce on entry | [Scalar conversions and service methods](tests/parity/scalars/contract.rt) |

Public point parameters and results use the SDK's `BytesN` representation.
A width check alone does not validate the point. Use the host operations
that enforce the checks your contract needs. Field parameters use `BytesN`.
They reject noncanonical encodings. Scalar parameters use `U256` and
reduce on decode. This also applies inside an eagerly decoded tuple and
when an element of a lazy SDK vector is read.

For example, `fn first(xs: Vec<Bn254Fr>) -> Option<U256>` can return
`xs.first().map(|x| x.to_u256())`. With an empty vector the result is
`None`. With a single encoded `11` the result is `Some(11)`. The
[coordinates contract](tests/parity/coordinates/contract.rt) has no
storage or caller effects. Its [paired checks](tests/parity/tests/coordinates.rs)
cover scalar addition, subtraction and multiplication, supported point
addition and multiplication, and SDK unary negation. An invalid field of
the correct width can trap even through `try_from_val`. The verifier
treats service results and negation as opaque and makes no claim about
the mathematics inside the host.

[Deployment](tests/parity/factory/contract.rt), [seeded randomness](tests/parity/random/contract.rt)
and [TTL extension](tests/parity/leases/contract.rt) have their own paired
contracts. The [method inventory](tests/parity/catalog.txt) maps each SDK
method to a runnable contract and export.

```rust
let args = MemberArgs::__constructor(&admin);
let code = ContractExecutable::Wasm(hash);
e.deployer().with_current_contract(salt).deploy_contract(code, args)
```

The [factory](tests/parity/factory/lib.rs) constructs a membership contract.
`MemberArgs` is generated by `#[contractargs]`. Supply `()`, a tuple
of up to 13 SDK-convertible items or a typed SDK vector. An actual
constructor must still agree with the count, order and types. Spec tuples
in exported signatures remain limited to 12 elements. `install` also
takes a `ContractExecutable` parameter, so it can use a Wasm hash or
a publisher's executable reference at runtime. A Rattle `uses` rule
for this method lists both possible creation imports.

The SDK accepts `IntoVal<Env, BytesN<32>>` for salts in `with_address`
and `with_current_contract`, and for the hash in `deploy`, `deploy_v2`
and `update_current_contract_wasm`. A 32-byte array or a private wrapper
with that conversion works in both method and qualified calls. A dynamic
`Val` must hold exactly 32 bytes. Convert a plain `Bytes` explicitly with
`BytesN::<32>::try_from(bytes)` and handle failure. The
`ContractExecutable::Wasm` variant still takes a `BytesN<32>` field.
For a digest returned by `e.crypto().sha256(&payload)`, write
`ContractExecutable::Wasm(digest.to_bytes())`. The enum constructor
requires an explicit conversion, even when a deployment method would
convert that same value automatically. This does not change the bytes
or the executable recorded in a contract instance.

`upload_contract_wasm` and `with_stellar_asset` take `IntoVal<Env, Bytes>`.
Pass an owned byte array, a `&[u8]` slice, a `&str` or an SDK byte value.
Upload returns `BytesN<32>`. In `deploy_v2` the caller evaluates the hash
and constructor arguments first. The SDK then converts the hash before
encoding the constructor arguments. An external executable reference
creates its tag after argument evaluation and before constructor encoding.
Use a digest directly as a salt. For a helper such as
`predict<S: IntoVal<Env, BytesN<32>>>(e: &Env, salt: S)`, either infer
`S` or call `predict::<Hash<32>>(&env, hash)`. A parameter of type `S`
or `&S` preserves the distinction from raw bytes. Call `hash.to_bytes()` before passing
it to an SDK method that requires `IntoVal<Env, Bytes>`.
The [deployment input guest](tests/host/tests/values/wire/deployment_inputs.rs)
records that order in instance storage. Its [host tests](tests/host/tests/values/wire/deployment.rs)
also inspect the child and the upgraded contract.

Run `SDK_TOOLCHAIN=1.96.0 make test-parity`. The
[constructor tests](tests/parity/tests/factory.rs) check that a
one-address vector sets the stored `Admin`. A two-address vector is
rejected. The same salt then succeeds with one address. The upgrade
tests check the new guest on the next invocation. These fixtures grant
no production upgrade authority. Protect deployment and upgrades in
an application, and preserve existing storage encodings.

When maintaining a [legacy guest](tests/parity/compat/lib.rs), keep
the deployment API consistent with its constructor. `deploy(hash)`
uses the original creation import. `deploy_v2(hash, args)` supplies
constructor arguments. Write `deploy_v2::<()>(hash, ())` or
`deploy_contract::<()>(ContractExecutable::Wasm(hash), ())` for a guest
with no constructor arguments. The result is the new address.
Reusing a salt for the same deployer fails.

The [quarter example](tests/host/tests/values/wire/constructor_thirteen.rs)
passes all 13 weeks to a constructor in one `ConstructorArgs` tuple.
Calling `install` with 2, 41 and `false` as the final arguments stores
the 13 primes from 2 to 41. With a different salt and `true`, the new
contract stores the reverse order. Call `weeks()` on the returned
address to read them. Each week is a separate constructor parameter.
A single tuple in a public specification still has a 12-element limit.

`update_current_contract_wasm(hash)` replaces the current executable
after a successful invocation. An unknown hash leaves it unchanged.
These test helpers accept arbitrary code in local hosts. Restrict
deployment and upgrades to an authorized policy in a real contract.

The same guest keeps the older `Ledger::protocol_version`, `Logs::log`
and `Prng::u64_in_range` calls. An inclusive singleton returns its only
member and a reversed range fails. `assert_in_contract!` is a test
guard with no enforcement in the release Wasm. Use `require_auth`
for authorization. The [older method tests](tests/parity/tests/compat.rs)
also check that argument evaluation survives release logging.
Two more deprecated names, `Env::logger` and `String::from_slice`, are still
callable in the pinned SDK. Prefer `e.logs()` and `String::from_str` in new
code. The `labels` method uses the old forms. `labels(29, true)` returns
`("label", 30)` and `labels(29, false)` raises contract error 29
through `Env::panic_with_error::<Error>`. It has
no storage or authorization effects.

### Older SDK type names

Prefer `storage::Storage` when naming the result of `e.storage()`.
The deprecated `soroban_sdk::data::Data` points to the same service.
The [compatibility guest](tests/parity/compat/lib.rs) reads an existing
key through that name.

```rust
let storage: soroban_sdk::data::Data = e.storage();
soroban_sdk::data::Data::persistent(&storage).has(&k)
```

On a fresh contract, `has_entry(39)` returns `false`. After
`verify_read(39, 7)` it returns `true`. The former checks a key without
writing or requiring a signer. The latter replaces a persistent value in
this local example. The alias changes neither the storage domain nor the
key encoding.

Use the full SDK wrapper names in new code. In `crypto::bls12_381` the
older `G1Affine`, `G2Affine`, `Fp`, `Fp2` and `Fr` names select the
corresponding `Bls12381` types. Both `crypto::bn254::Fr` and
`crypto::BnScalar` select `Bn254Fr`. Use a module qualifier or rename
the import if you use both `Fr` types. The `old_shapes` example returns
the three input byte buffers in the order `a, b, b, c` and the two
scalar representations. It has no storage or authorization effects.

### Accounts that delegate authorization

The [account pair](tests/parity/account/contract.rt) implements
`CustomAccountInterface` on the contract struct. Its associated types can
come before or after the method. The [account guest](tests/parity/account/contract.rt)
uses qualified SDK types for the digest and authorization contexts.
Reordering the declarations does not change what a signer approves.
It imports the SDK's
`auth` declarations, includes `__check_auth` and exercises an actual signed
invocation. Contract builds use the [included auth types](src/soroban/stdlib/auth.rt).

A contract account can restrict which calls a second account may approve. The [delegating account](tests/fixtures/delegated_account.rt) checks the target and method inside `__check_auth`. It reads `custom_account::get_delegated_signers()`, checks that the expected delegate is the only signer, then calls `custom_account::delegate_auth(Delegate.get())`. The corresponding rule is `authorizes { custom_account::delegate_auth(Delegate) }`.

The [SDK test](tests/host/tests/probe/delegates.rs) constructs an `AddressWithDelegates` authorization entry. The host routes it to a [second account](tests/fixtures/account.rt) that checks two Ed25519 signatures. The signatures authorize this particular invocation, including the network, nonce and expiration ledger.

#### Validate the entire delegate list first

The [modular account](tests/parity/stellar/rules/modular_account.rules)
saves one `env.custom_account().get_delegated_signers()` snapshot. It
rejects an empty list and checks all addresses against its persistent
registration table in a first pass. A second pass requests authorization
in the same order. Refer to the SDK getter directly in the rules.

```rust
traps_if { env.custom_account().get_delegated_signers().is_empty() }
authorizes {
    for i in 0..env.custom_account().get_delegated_signers().len() {
        env.custom_account().delegate_auth(&env.custom_account().get_delegated_signers().get_unchecked(i))
    }
}
```

The accompanying `reads` and `ensures` rules name the marker for that
same address. The [two-pass check](src/soroban/proof/iteration/delegation.rs)
requires both loops to use the original snapshot. A call interleaved
with membership checks, a swapped loop or a skipped position invalidates
the proof. The host decides whether each delegate accepts.

### Signatures and a per-token authorization policy

In the [signed account](tests/parity/stellar/rules/account.rules),
`__check_auth` first calls a helper with the SDK digest and a signature
vector. Give each position an indexed membership rule, a comparison
with the preceding public key when `i > 0`, and the exact validation
request.

```rust
validates { for i in 0..signatures.len() {
    env.crypto().ed25519_verify(
        &signatures.get_unchecked(i).public_key,
        &signature_payload.clone().into(),
        &signatures.get_unchecked(i).signature,
    )
} }
```

The signature vector must be nonempty. On success, keys are registered
and strictly increasing, and the contract requested validation once per
position with that key, the invocation digest and the supplied signature.
The proof checks the requests. It trusts the host to perform verification.

Use a separate index for the authorization contexts. The signature count
and context count can differ. In a rule of the form
`for (j, previous, updated, token) in 0..auth_context.len()`, the four
fresh names mean the context position, the local map before and after the
step, and an arbitrary key of that map. Use the same bindings for each
context rule. The map comes from `Map::<Address, i128>::new(&env)` just
before the context loop. Only that map may carry state into the next step.
The updated map is available in a postcondition, outside `old(...)`.
In addition to checking the initial empty map, the proof checks an
arbitrary key on each successful transition. If a value survives at that
key it must still decode as the declared SDK type. Caller-supplied maps
do not have this guarantee.

For example, this part of the policy keeps balances unchanged when all
owners signed and protects other tokens on a partial approval.

```rust
ensures { for (j, previous, updated, token) in 0..auth_context.len() {
    if signatures.len() == instance[DataKey::SignerCnt].unwrap() {
        previous.get(token) == updated.get(token)
    } else if let Context::Contract(c) = auth_context.get_unchecked(j) {
        c.contract != env.current_contract_address()
            && (c.contract == token || previous.get(token) == updated.get(token))
    } else {
        false
    }
} }
```

The full rule also checks the selected token. With partial approval,
`transfer` and `approve` use argument 2 and `burn` uses argument 1,
counting from zero. The first covered spend starts at the stored limit.
Later spends use the remaining balance. With a limit of 100, a transfer
of 60 leaves 40, so a subsequent burn of 45 cannot succeed in that
invocation. An unconfigured token has no such limit. The map is local
to one authorization.

The [proof pass](src/soroban/proof/iteration/signed.rs) checks the
inlined helpers, their early exits and the caller's `?` propagation.
It proves the map starts empty and checks a step with an arbitrary
predecessor map and key. A successful one-step witness prevents a
vacuous proof. It does not cap the actual vector lengths. The rules
constrain successful paths. They do not guarantee acceptance, select
a particular denial code, or establish nonce validity, host budget
or the behavior of the called token.

### Shared executable references

The [SDK-style registry](tests/fixtures/sdk_releases.rt) publishes a
Wasm hash with `env.executable_refs().set(&tag, &hash)`. The tag is a
`String` and the hash is a `BytesN<32>`. A tag and a persistent string
key can have the same text without sharing a value. In rules use
`executable_refs[tag]` for the optional hash.

Use `get`, `has`, `extend_ttl` and `extend_ttl_with_limits` on the
reference handle. The host permits replacing the hash. It does not
support deleting the tag. For an upgrade, call
`env.deployer().update_current_contract` with either descriptor. You can supply it inline, keep it in a local binding or pass a typed value to the method.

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
callee requires its own source and specification. The
[linked vault scenario](verification.md#link-the-regulated-vault) also
checks the composition of three pinned artifacts. Its conclusions are
specific to the roles, initial state and transaction sequence in that profile.

1. The [source projection](src/soroban/proof/projection.rs) emits total functions for Rattle and AnTT. It handles scalar equalities up to 128 bits, selected arithmetic and structural checks on effects. If both operands are known to be `Some`, it compares the values inside. Returning a stored value unmodified with `if let Some` and a literal fallback uses the same input as `unwrap_or`. Arithmetic in a branch still has its own obligation. The projection separates equalities joined by `&&` so each can be proved independently. For a rule such as `a == b || Balance[a] == old(Balance[a]) - n`, the arithmetic check evaluates the debit under distinct address keys. A separate `a != b || Balance[a] == old(Balance[a])` checks self-transfers. The projection specializes up to eight such address comparisons per phase. For up to eight branch tests comparing a single unsigned argument with small integer constants, it [partitions the domain](src/soroban/proof/projection/paths.rs) at those constants. This lets the body and a postcondition use different tests for the same interval. When selecting a variant leaves a comparison between two unsigned payloads, it can split that case again into less, equal and greater. It identifies the payloads only on the equality branch. When an exact input ordering makes a precondition false, that ordering contributes no postcondition claim. A symbolic condition that cannot be decided keeps the ordering in the model. The [partition tests](tests/internal/paths.rs) include a symbolic check of the covered inputs. It keeps general disjunctions intact for the Wasm check. External values and unsupported numeric subexpressions become parameters. Inspect `model.rt` for the exact obligations.
2. The [Wasm decoder](src/soroban/backend/lift.rs) reconstructs the canonical bytes, rejects any mismatch and reads the actual method instructions. It interprets validated helper calls using the compiler's models. The [Z3 pass](src/soroban/proof/) checks typed guards, checked arithmetic including wide integers, aliases, postconditions and effect arguments on bounded paths. For a [terminal vector loop](#verifying-a-vector-loop), it checks the entry and the transition for an arbitrary item.
3. These checks trust the compiler's translations and helper semantics, the solver and the Soroban host. External returns are symbolic. The proof can require a particular call and reason about its result. It cannot prove the callee's implementation, signature validity, hash properties, available budget, fees, storage availability or a network outcome. The [SDK host tests](tests/README.md#stellar-sdk-host) exercise actual Wasm separately.

The [side-by-side tests](tests/parity/) run independently compiled Rust
and Rattle guests to check the compiler's assumptions. They can catch a
shared mistake in the emitter and its proof model. Neither proof covers
machine-level timing, memory access patterns or information leakage.

The two passes do not cover arbitrary loops, recursion, all Rust SDK operations or every business rule in another project. Timeouts, unknown solver results, unsupported proof constructs and unprovable claims block a verified build. A counterexample containing `address #N` uses an abstract identity. An iteration number identifies a possible step, without constructing the preceding calls.
