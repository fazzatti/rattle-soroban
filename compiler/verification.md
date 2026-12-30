# Soroban verification in 0.4.0

Can a delegate move tokens to the owner's own address without spending its
allowance? The [fixed-issuance token](../examples/sep41/token.rt) answers
both halves separately. The balance stays the same. A positive authorization
is still spent exactly once.

Run the examples below from the repository root with the
[local compiler](../README.md#build-locally) on `PATH`. No RPC or account is
needed. If you want to try a failing case first, start with the
[three small programs](../examples/proof-review/) used by the CLI tests.

```sh
work=$(mktemp -d)
rattle-soroban verify examples/sep41/token.rt --function transfer_from --expand --explain
rattle-soroban build examples/sep41/token.rt --profile sep41@0.5.2 \
  --smt-dir "$work/token" -o "$work/token.wasm" --explain
```

The first check includes the selected method and its local dependencies.
The second runs both proof stages across the contract. It adds a pinned
[interface and behavior checklist](#the-token-profile) and saves a review
bundle. Look for `Checked scope`, `modeled cases` and `Checked profile`.
Use the [editor commands](../editor/#check-a-proof) for individual checks.

### Choose a contract question

| What do you want to check? | Start here | Try it on |
| --- | --- | --- |
| Does a delegate spend exactly once, even on a self-transfer? | [Balance and grant rules](#reuse-a-rule) | [SEP-41 token](../examples/sep41/) |
| Which error comes first when a request fails two checks? | [First errors and feasible cases](#require-a-case-or-a-refusal) | [Delegated transfers](../examples/sep41/token.rt) |
| Must a read renew a balance, and how far? | [Requests and actual deadlines](#require-a-renewal) | [Balance lookup](../examples/sep41/token.rt) |
| Which quote priced a withdrawal, and who gets the rounding unit? | [Named replies and rounding](#name-a-quote) | [Vault](../examples/vault/) |
| Which checks repeat for each recipient in a batch? | [Batch steps and writer checks](#regulated-assets-and-batches) | [Token and policy](../examples/rwa/) |
| Can an enumeration return the wrong collectible after a swap? | [Inverse indexes](#collectibles) | [Collectible](../examples/collectible/) |
| Does a refused payout leave the shares intact? | [Linked settlement](#link-the-regulated-vault) | [Three bindings](../examples/regulated-vault.toml) |
| Can a refactor drop a guarantee without changing the guest? | [Compare and replay](#compare-a-change) | [Small review exercise](../examples/proof-review/) |
| What did the release actually check? | [Results per example](#reproduce-the-five-examples) | [Reviewed inventory](#check-the-reviewed-example-inventory) |

## Bring an existing contract to 0.4.0

Start with your reviewed `.rt` source and its original build inputs.
Keep deployed modules, approved evidence and storage layouts separate.
The new proof vocabulary is opt-in. Existing positional replies and
optional lifetime permissions still work. Choose `renews` when a request
must actually happen, or `rejects` when the first error matters.

A 0.3.0 proof directory predates the two-stage receipt. Rebuild the
**reviewed source first** with 0.4.0. Use the same import files, profile
and optimization settings you will use for comparison. Inspect the
[scope](#read-a-proof-as-a-promise) and assumptions before accepting this
baseline. Save the next candidate in another directory. Never create a
baseline from the candidate after a comparison fails. Changing the compiler
binary, prover or model also requires reviewing a new baseline.

Proof-only changes should leave the module byte-identical with the same
compiler, flags and executable source. A compiler version change can
change the embedded metadata. Compare the interface, storage keys and
upgrade path separately before replacing a deployed module. In particular,
a new constructor proof does not initialize existing accounts or balances.

## Read a proof as a promise

1. Start with **who** can request the operation. Write `requires_auth` and
   any nested authorization requests explicitly. A check establishes that
   the guest requests authorization in the required order. Acceptance of
   the request, signatures and account policies are separate matters.
2. Specify **where success is promised**. Multiple `requires` clauses form
   one conjunction. In its absence success is conditional. Every checked
   unit still needs a feasible modeled success. `ensures` describes success
   in the declared domain. `traps_if` excludes success without naming an error.
3. Specify **which requests are allowed or required**. `reads`, `modifies`
   and `uses` bound effects. An omitted read set is open. `reads {}`
   forbids reads. An omitted write set permits no writes except those
   explicitly authorized by a renewal rule. Requests such as `calls` and
   `emits` are exact ordered lists within each category on success. The
   local proof does not impose one order across every category.
4. Add **what must change**, **what must stay unchanged** and **which cases
   must exist**. A frame can forbid a second debit without forcing a first
   debit. A successful case at zero cannot establish that a positive amount
   can move. Use a law and a `cover` for these different questions.
5. Verify the **whole contract** for statements about all writers. Check
   other contracts separately, or select the supported
   [linked scenario](#link-the-regulated-vault). A request to transfer
   assets by itself establishes no payout.

`--expand` shows pending obligations, including applied rules. `--explain`
shows the checked scope, property IDs, origins and assumptions after both
stages finish. The first characters of an ID identify a typed property.
Use the full ID in the receipt to distinguish repeated copies.

## Reuse a rule

Import only the proof modules needed by the file. Imports, predicates,
groups and invariants add no runtime check, storage key or ABI export.

```rust
use rattle::proof::{fungible, grant};

conditions spend_grant(owner: Address, spender: Address, amount: i128) {
    apply { grant::spend(Allowance[pair(owner, spender)], amount) }
    cover { no_grant: amount == 0 && !Allowance.has(pair(owner, spender)) }
}
```

In the following shortened excerpt, `Balance` is a persistent address table
and `Allowance` is a temporary table keyed by `pair`. The [full example](../examples/sep41/token.rt)
keeps the shared spending cases in `spend_grant`. The group
`transfer_outcomes` adds `grant::transfer_errors` and the two dated
transfer cases. Both group bodies are ordinary typed checks.

The token's `transfer_from` and `burn_from` now use eight local rule
lines each, down from 53 lines across the pair in v0.3.0. Count the
lines between the signature and the function body, excluding comments
and whitespace. The shared declarations take another 23 lines including
their six required cases. The existing `pair` constructor and its `#[view]`
annotation take four. The `fungible` and `grant` definitions ship with
the compiler. Run `--expand` to inspect what they add.

```rust
requires_auth { spender }
requires { fungible::can_move(Balance, from, to, amount) && grant::available(Allowance[pair(from, spender)], amount) }
reads { Balance[from], Balance[to], Allowance[pair(from, spender)] }
modifies { Balance[from], Balance[to], Allowance[pair(from, spender)] }
apply { fungible::move_exact(Balance, from, to, amount) }
apply { spend_grant(from, spender, amount) }
apply { transfer_outcomes(spender, from, to, amount) }
emits { Transfer(from, to, amount) }
```

Keep policy choices visible. An authorization by the owner, a delegate or
a manager has different consequences. None of the balance laws select an
authority or add a success assumption. Use ordinary
[typed condition groups](soroban.md#reuse-conditions) to combine built-in
rules with local predicates. Groups can invoke library rules. User groups
cannot recursively apply one another. Use `--expand` to see the site,
the actual arguments (such as `owner = from`), and the expanded
constraints. A local group is organizational. Every obligation still
belongs to the method applying it. A binding that needs a ledger reading
must have an `Env` parameter in that method.

### Balance laws

| Form | Scope |
| --- | --- |
| `fungible::can_move(B, from, to, n)` | Requires `0 ≤ n ≤ B[from]` and space for a positive credit to a different recipient. |
| `apply { fungible::move_exact(B, from, to, n) }` | Excludes invalid moves. Checks the exact debit and credit or the unchanged aliased balance, a nonnegative sender and conservation. Confines changes in `B` to these keys. |
| `apply { fungible::burn(B, from, n, Supply) }` | Excludes negative and excessive amounts. Checks the exact debit and a matching decrease in supply. |
| `apply { fungible::issue(B, to, n, Supply) }` | Excludes negative amounts. Checks the exact credit and a matching increase in supply. |

Omit the last `Supply` argument when the token has no such field. The
fixed-issuance example instead tracks destruction through its declared burn
event. The implicit `confines` restrictions are independent of the caller's
`modifies` list. Widening that list cannot authorize a change to someone
else's balance or grant within a bound family. Check other families with
the ordinary frame. For a muxed recipient, credit `to.address()` and verify
the optional ID in the event separately. `Some(0)` and `None` are different.

### Grant layouts and time

The record form is `Allowance[pair(owner, spender)]`. Bind an input key or
a direct `#[view]` constructor returning the two address fields `owner` and
`spender` in those roles. The value has `amount: i128` and
`live_until_ledger: u32`. The adapter checks the key construction and
temporary storage class. It rejects swapped or duplicated fields.

A vault may instead bind two persistent tables with the same address pair.

```rust
apply { grant::spend(grant::split_or_zero(Allowance[(from, spender)], Expiry[(from, spender)]), amount) }
```

- `grant::split` requires a stored amount and deadline for a live grant.
  `grant::split_or_zero` models a getter that reads a missing deadline as
  zero. This distinction is observable at ledger zero. Use
  `invariant { grant::paired(Allowance, Expiry) }` to establish matching
  presence from a fresh installation.
- `grant::remaining(slot)` is zero on absence or logical expiry. The last
  ledger is inclusive. `grant::available(slot, n)` checks the layout's
  success conditions. The temporary implementation also rechecks the
  network maximum on a positive spend. At zero it checks any live amount
  for nonnegativity.
- `apply { grant::approve(slot, n, until) }` checks replacement, including a
  stored zero, and excludes a negative grant, a deadline beyond the cap or
  a positive grant in the past. `grant::spend` checks the exact remaining
  amount, preserved deadline and presence rules. It gives the owner no
  automatic exemption. It checks the state change even on a self-transfer.
- `grant::transfer_errors` and `grant::burn_errors` bind the error names of
  this token's policy. Keep `rejects` inline for a different policy.
  Inspect the expansion to review precedence.

A grant's **logical deadline** and its **storage lifetime** are separate.
An expired value can still be present. An archived or missing entry cannot
be read as a live grant without the appropriate host behavior.

## Require a case or a refusal

A successful `cover` is existential. It observes **initial storage**, method
inputs, the ledger, available replies and the actual return value. A
rejection case observes the first matching contract error outside the
success promise. Give each optional label a unique name in its method.

```rust
cover { self_transfer: amount == 3 && from == to && Balance[from] == 12
    && Allowance[pair(from, spender)].amount == 7 && env.ledger().sequence() == 80
    && Allowance[pair(from, spender)].live_until_ledger == 80 }
```

This example makes a self-transfer of three feasible at the last ledger.
The **universal** balance and grant rules establish that the balance
remains twelve and the grant drops to four. The case alone establishes
neither. A missing reply, invalid projection or undefined arithmetic cannot
supply a witness. Contradictory cases fail individually.

Compare `one_ledger_late`. At ledger 81 the grant record can still exist
with 4 units. Its business deadline was 80. A positive request must return
`InsufficientAllowance`. Storage lifetime and logical expiry are separate.
The [paired host test](tests/host/tests/sep41.rs) constructs these starting
conditions with public calls and checks both implementations across the
ledger change. Two separate `cover` clauses by themselves make no claim
about how the initial state was reached.

The [token](../examples/sep41/token.rt) pairs its `approve` preconditions
with explicit error priorities.

```rust
rejects {
    amount < 0 => FungibleTokenError::LessThanZero,
    amount >= 0 && (live_until_ledger > env.ledger().max_live_until_ledger()
        || (amount > 0 && live_until_ledger < env.ledger().sequence()))
        => FungibleTokenError::InvalidLiveUntilLedger
}
cover { precedence: amount < 0 && live_until_ledger > env.ledger().max_live_until_ledger()
    => FungibleTokenError::LessThanZero }
```

`rejects` is universal for each selected input. Cases must be disjoint and
each must have a witness. With `requires` the two lists together must
account for the whole input domain. Give higher priority to an earlier
check by explicitly excluding its condition from later guards. The
compiler checks the numeric contract error and its tag at the first
failure, including a propagated error return. An earlier arithmetic trap,
a caught error or a different discriminant cannot stand in for that
failure. Use `traps_if` when only failure matters. Uncaught failures
discard business state and events under the host rollback assumption.

### Require a renewal

A getter from the token makes a request only on a live entry.

```rust
reads { Balance[id] }
renews {
    if Balance.has(id) {
        Balance[id].extend_ttl(BALANCE_TTL_THRESHOLD, BALANCE_EXTEND_AMOUNT)
    }
}
ensures { !Balance.has(id) || live_until(Balance[id]) >= old(live_until(Balance[id])) }
```

`renews` gives permission and requires the exact ordered keyed extension
requests on success. `renews {}` forbids any. Retain ordinary `modifies`
for value writes. An extension listed in `modifies` alone is optional.
Keep explicit extensions in one of the two lists. Instance and code TTL
use the existing host-effect rules.

`live_until` reads an absolute ledger, while a threshold or target is a
relative number of ledgers. Require presence before observing it. The
checker follows writes and removals to the same key, including aliases.
For a new entry it uses a symbolic initial deadline within the permitted
range. This avoids relying on a particular network's creation TTL.

- Legacy extension is eligible when remaining TTL is **at most** the
  threshold. The threshold cannot exceed the target. Renewals never shorten
  an existing longer lifetime.
- For `extend_ttl_with_limits(target, min, max)` the upper bound limits
  added ledgers. A smaller increase than the lower bound does nothing.
  The lower bound cannot exceed the upper bound.
- A persistent target is capped by the modeled maximum ledger. An
  out-of-range temporary target is invalid. A required request needs a
  valid key and bounds even if the author never mentions `live_until`.

See the [boundary tests](tests/typed/proof_library.rs) and
[host storage semantics](https://docs.rs/soroban-env-host/30.0.1/src/soroban_env_host/storage.rs.html).
The checker assumes that required persistent entries can be restored.
It makes no promise about future network settings, rent or availability.

## Name a quote

Repeated calls to the same client can have different replies. Label each
request at its declaration. This [vault](../examples/vault/vault.rt)
asks for a price only if the limit check allows it.

```rust
calls {
    if Supply < i128::MAX - Virtual { limit: token::balance(Asset, env.current_contract_address()) },
    if Supply < i128::MAX - Virtual && response(limit) < i128::MAX {
        price: token::balance(Asset, env.current_contract_address())
    }
}
```

Labels resolve to declared slots in the current phase. A skipped call has
no reply. Guard uses of `response(price)` accordingly. The positional
`response(0)` spelling still works. A name adds neither a call nor an
assumption that the two observed balances agree.

### State the rounding direction

For `preview_deposit`, the result is a share amount. The zero path skips
the call altogether.

```rust
calls { if assets > 0 { price: token::balance(Asset, env.current_contract_address()) } }
ensures { vault::deposit_floor(result, assets, Supply, Virtual, response(price)) }
cover { donated: assets == 1 && Supply == 0 && Virtual == 1 && response(price) == 1 && result == 0 }
```

All four predicates take `(output, input, supply, virtual_shares, quoted_assets)`
as `i128` values. Use `old(Supply)` when settlement changes supply. Set
`S = supply + virtual_shares` and `A = quoted_assets + 1`.

| Predicate | Numerator N | Denominator D | Constraint on output q |
| --- | --- | --- | --- |
| `vault::deposit_floor` | assets × S | A | qD ≤ N < (q+1)D |
| `vault::mint_ceil` | shares × A | S | (q−1)D < N ≤ qD |
| `vault::withdraw_ceil` | assets × S | A | (q−1)D < N ≤ qD |
| `vault::redeem_floor` | shares × A | S | qD ≤ N < (q+1)D |

For positive inputs the law establishes nonnegative reserves, positive
scale, adjusted reserves within `i128` and equality to a wide quotient.
An [independent interval lemma](src/soroban/proof/economics.rs) connects
the quotient to the inequality. A zero input requires zero output and no
price observation. `vault::scale(Virtual, decimals_offset)` checks the
eleven integer powers of ten from offset zero through ten independently
of the contract's scale loop.

## Check every writer

Declare invariants at module level. The following examples belong to
different contracts. Pick the appropriate layout.

```rust
invariant { Supply == sum(Shares) }
invariant { for owner in keys(Shares) { Shares[owner] >= 0 } }
invariant { grant::paired(Allowance, Expiry) }
```

The [vault](../examples/vault/vault.rt) uses all three. The
[fixed-issuance token](../examples/sep41/token.rt) uses a different
conservation relation.

```rust
invariant { sum(Balance) + burned(Burn) == ISSUANCE }
```

`sum` is an accounting relation over stored balances. `burned` is a
logical cumulative amount of the specified successful burn events.
There is no on-chain scan or extra counter. The proof checks the fresh
constructor and preservation at successful method boundaries using actual
decoded writes. Each key contributes the change between its old and
new values, with aliases accounted for. Removing a key removes its
contribution. An unrelated exported writer cannot escape this obligation
by declaring a narrow local success condition. A focused proof covers only
the selected steps. Upgrades, migrations and preexisting state require a
fresh argument.

### Regulated assets and batches

The [regulated asset](../examples/rwa/rwa.rt) ties `Supply` to balances
and bounds each stored lock. Its batch transfer applies an ordinary law
at every step.

```rust
invariant { for owner in keys(Locked) { Locked[owner] >= 0 && Locked[owner] <= Balance[owner] } }
```

```rust
apply { for i in 0..recipients.len() {
    fungible::move_exact(Balance, from, recipients[i], amounts[i])
} }
```

Each step starts from the preceding step's state. A repeated recipient
receives each credit. A sender appearing in the list keeps its own balance
for that item. The prefix lemma checks the effect on an arbitrary observer.
The supported terminal traversal also checks loop structure and local
requests. This is a functional statement about successful calls. A large
batch can still exhaust transaction resources.

The [batch example](../examples/rwa/rwa.rt) asks for both boundaries.

```rust
cover { uneven: recipients.len() != amounts.len() => RWAError::BatchSizeMismatch }
cover { for i in 0..recipients.len() {
    i == 1 && recipients[0] == recipients[i] && from != recipients[i] && amounts[i] > 0
} }
```

The first case must exit with that error before the loop. The second
requires a feasible arbitrary step with a repeated recipient. Neither case
asserts that a specific history of the prefix ran. A successful entry
witness would only reach the loop. Use the per-item form for successful
cases in an independent traversal.

The [policy contract](../examples/rwa/policy.rt) uses
`policy::eligible(until, permitted)` with a strict timestamp comparison.
At exactly `until` the identity is invalid. `policy::unlocked(Balance,
Locked, owner)` checks balance against the lock. `policy::daily_cap(Sent,
account, limit)` bounds the current UTC day bucket computed with integer
division by 86,400. An additional explicit equation checks the update.
Recovery, forced movement and ordinary transfer have separate policies.

### Collectibles

The [collectible](../examples/collectible/collectible.rt) binds both owner
and global enumeration to a single invariant.

```rust
invariant {
    nft::enumerated(Owner, Count, Index, Tokens, GlobalIndex, GlobalTokens, Supply, Next)
}
```

It relates ownership, counts, token positions and reverse lookups in both
directions. A swap with the last item must repair the moved token's index.
`apply { nft::owner(Owner, token_id, to) }` requires the new owner to be present
and equal to `to`. `apply { nft::clear_approval(Approved, Until, token_id) }`
requires both approval entries to be absent. Bind the table names and
`u32` identifier used by your own contract. Check operator rights, royalties
and range limits separately. See the [induction checker](src/soroban/proof/invariants/enumeration.rs)
for the supported layout.

## The token profile

The [pinned SEP-41 draft 0.5.2](https://github.com/stellar/stellar-protocol/blob/2f46a44460e3b5bf8cad2c71ac74b1b220e24834/ecosystem/sep-0041.md)
is the reference for `--profile sep41@0.5.2`. This is a conservative local
checklist for the SDK event forms supported here.

| Checked by the profile | Supplied separately |
| --- | --- |
| Ten required signatures and an explicit domain, reads and guarantees on each | The substance of each getter, including metadata and expired allowances |
| First-argument authorization, write bounds, excluded paths and event rules for the five mutations | Grant layout, exact movement, who can issue, deadlines and application errors |
| A positive success per mutation and both plain and present-zero muxed transfers | Policy for zero, aliases, equal deadlines and administrative roles |
| Required event exactly once, required topic prefix and values, amount and relevant expiry or muxed ID | Extra application events and their own declared schemas |

The checker inspects the actual lifted event arguments and event schema.
It requires a single whole-method trace for each mutation. The SDK muxed
ID in this profile is a `u64`. Passing the checklist certifies only these
obligations under the stated model. A getter with a weak postcondition
can still omit a useful promise. Read the [token's own laws](../examples/sep41/token.rt)
and review their expansion. The TTL constants and specific error order in
that example are implementation choices. No profile issues a general
standard-compliance certificate.

## Link the regulated vault

What happens if Bob has shares but the underlying asset refuses to pay
him? Run the [pinned scenario](../examples/regulated-vault.toml) in the
same shell as the token example.

```sh
rattle-soroban verify-linked examples/regulated-vault.toml --smt-dir "$work/linked"
```

`regulated-vault@1` is a closed scenario for three specific CPU modules
under protocol 30. Source and Wasm digests bind all roles. The command
rebuilds the three contracts, checks their local proofs and executes the
linked final instructions using a shared transaction journal. The identity
and compliance clients both resolve to the same policy instance.

| Steps | Expected outcome |
| --- | --- |
| 1–3 | Alice starts with 100,000,000 asset units. The unenrolled pool causes refusal 3. After issuer enrollment, depositing 20,000,000 creates exactly that many shares. |
| 4–5 | Alice transfers those shares to Bob. His redemption reaches the policy and fails with code 3. The debit and supply change roll back. |
| 6–7 | The issuer enrolls Bob in disallowed country 2. The next redemption fails with code 4 and retains his shares. |
| 8–9 | Enrollment in allowed country 1 permits the same retry. Exactly one share debit and one matching asset payout commit. |

The redemption is symbolic throughout **1 through 20,000,000**. Each step
also needs feasible witnesses at both endpoints. Check the per-step trace
for target addresses, arguments, authorization requests, balance snapshots,
daily accounting, storage and events. Failure checks compare the first
policy error, committed effects and the presence and value of touched
keys. The [SDK host fixture](tests/parity/tests/apps/vault/rwa.rs) supplies
a separate end-to-end check at concrete amounts.

The [scenario definition](src/soroban/proof/linked/scenario.rs) states the
initial storage and assumes distinct participants, unit price, ledger
100, timestamp 1,000, maximum live ledger 1,000,100, eligibility expiry
2,000, successful authorization, sufficient resources, host rollback and
no intervening activity. This is a conditional transaction theorem over
a specific sequence. The seed state is given. The proof does not derive
it from deployment history. Other assets, upgrades, arbitrary account
policies, reentrancy and open dispatch need their own argument.

To review an intentional change, build the CPU module with `--optimize-for
cpu`, inspect its local proof and compute the SHA-256 of the exact source
and guest. Review the corresponding binding in the manifest. A changed
digest invalidates the link. Updating the digest alone cannot make a
different target or an incorrect trace pass. Use a fresh output directory.

## Inspect and replay evidence

Use a new or empty directory for `--smt-dir`. A completed receipt cannot
be replaced by a replay. Keep the whole directory and treat it as source-bearing
material. The proof bundle can include source, models and input values.

| File | What it records |
| --- | --- |
| `spec.json` and `model.rt` | Rebuild inputs for the Wasm check and the projected upstream proof program |
| `receipt.json` | Completed typed review, tool and artifact digests, assumptions, stage, dependencies, expanded rules, authorizations and property IDs |
| `queries.json` | File digests and per-unit inventory of obligations, induction steps, cases, reads, writes and renewals |
| `*.smt2` and `induction/` | Violation formulas that must return **UNSAT** |
| `cases/*.json` | Required **SAT** queries with labels and pinned input words, including the implicit modeled success |
| `link.json` and `transitions/` | For a linked run, the final index and transition obligations alongside three local bundles and Wasm files |

A unit may represent a method, a loop step or an account-policy check.
Several obligations can share one violation query. This is why the count
of solver files differs from the count of obligations. Open the unit's
`claims` array for the violation label and origin of each check in solver
order. A `rule` index is local to that lifted unit. A `group` names a
collective check. A case establishes
feasibility in the model. It does not supply a sequence of real transactions
that constructs the modeled state.

Run these from the repository root with Python 3.11 or later and `z3` on `PATH`.

```sh
rattle-soroban verify "$work/token/spec.json" "$work/token.wasm"
python3 -B compiler/tests/parity/resources/replay.py --bundle "$work/token" "$work/token.wasm" --jobs 1 --timeout 90
python3 -B compiler/tests/parity/resources/replay.py --linked "$work/linked" examples/regulated-vault.toml --jobs 1 --timeout 90
```

The first command rechecks the specification against the supplied guest.
The standalone script checks the saved queries and expected outcomes,
including the profile-specific obligations in a profile bundle. It does
not rerun the upstream prover or certify the translation into logic.
Rebuild from source for a fresh two-stage result. Preserve the original
approved artifacts separately. Digests bind contents and do not designate
who authorized them.

### Compare a change

```sh
rattle-soroban verify examples/sep41/token.rt --profile sep41@0.5.2 \
  --compare "$work/token/receipt.json" --explain
```

Use the previous **approved** receipt and a separate output directory.
Select `--optimize-for memory` on `verify` or `build` to check that guest.
The editor matches the baseline's optimization goal. An explicit change of
goal on the CLI is reported and both artifacts have to verify.
The checker reconstructs the old contract, checks the current tools and
model against the receipt, validates the indexed files, recomputes the
lifted proof and requires the old source theorem as well. The same source
theorem can serve identical models. Missing evidence, a mismatched
profile, changed ABI, storage, views or assumptions stop the comparison.
Ordered permissions and traces must agree. Invariants and required cases
must survive.

For the supported total scalar fragment the solver also accepts changed
predicates when the old success domain implies the new one, old exclusions
are retained and the new postconditions imply the old ones over independent
results and post-state observations. An unsupported implication requires
review. A failed comparison can indicate insufficient evidence even when
both programs pass independently. Run the [comparison exercise](../examples/proof-review/)
to see an accepted strengthening and a rejected narrower domain.

### Reproduce a failure

Use `verify file.rt --counterexample case.json` with a new file. A
satisfiable violation can capture a case. A timeout, parse error or missing
dependency cannot. Use `replay-case file.rt case.json` with the same
optimization target. The checker reconstructs the formula and pins inputs,
observations and failed obligations. The file supplies data only.

A successful replay reproduces the **failure**. `--host-test new.rs` emits
a Rust integration test only for supported, successful scalar calls that
need no fabricated host state. The [worked example](../examples/proof-review/)
includes the expected value and commands. Symbolic addresses, aggregate
handles and hypothetical client replies are model values. Reproduce those
with a separate SDK fixture when concrete setup is available.

## Reproduce the five examples

Run [`make verify-examples`](tests/#soroban-verification) with Z3
available. The driver builds both optimization targets, compares each
memory build to its CPU receipt, repeats the Wasm check and replays
the archived queries. These are the 0.4.0 counts **per target**.

| Example | Exports | Explicit success domains | Units | Properties | Invariants | Writers | Obligations | Cases |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Token](../examples/sep41/token.rt) | 11 | 11 | 11 | 124 | 2 | 7 | 285 | 68 |
| [Vault](../examples/vault/vault.rt) | 26 | 1 | 26 | 168 | 3 | 11 | 540 | 64 |
| [Regulated token](../examples/rwa/rwa.rt) | 48 | 0 | 55 | 307 | 3 | 36 | 1,271 | 119 |
| [Policy](../examples/rwa/policy.rt) | 12 | 1 | 12 | 69 | 0 | 9 | 181 | 19 |
| [Collectible](../examples/collectible/collectible.rt) | 24 | 0 | 24 | 142 | 1 | 19 | 522 | 58 |
| **Total** | **121** | **13** | **128** | **810** | **9** | **82** | **2,799** | **328** |

The counts include constructors and seven extra batch units. Every unit
has a bounded read set. For 108 exports the guarantees on successful
returns are conditional on success. A concrete success witness does
not promise that every input succeeds. Writers count methods with a
potential write or renewal once each. Properties count expanded inventory
rows. The Wasm checks include induction and can group many obligations
into one query. For each target all 139 violation queries returned UNSAT
and all 328 witness queries returned SAT.

[Negative controls](tests/proof_scenarios.rs) change the contracts one
rule at a time. The 25 directed changes cover nine token cases, six
collectible, five vault, three regulated token and two policy. Each must
compile, then fail for the intended reason. Another 17 cases check
front-end diagnostics separately.

The [linked example](#link-the-regulated-vault) runs separately with its
pinned builds. Its nine steps check 294 obligations. Independent replay
checks 333 queries (113 UNSAT and 220 SAT). These counts describe this
fixture and its assumptions. They are separate from the two local runs.

### Check the reviewed example inventory

A change can drop a guarantee in both builds and leave their counts equal.
For these five fixtures the [release inventory](../release/example-proofs.json)
records the ten module hashes, counts, and the typed guarantees of each
method and item step. It also records the assumptions, dependencies,
invariants and linked outcomes through content hashes. An added or
changed rule requires review even if it strengthens the old guarantee.

From the repository root with the local compiler built and Z3 on `PATH`,
run the same checks as CI. Choose a new directory for each run.

```sh
review=$(mktemp -d)
python3 -B compiler/tests/verify_examples.py --out "$review/proofs"
python3 -B release/proof_inventory.py "$review/proofs"
python3 -B release/tests/linked_replay.py "$review/proofs"
```

Expect `All ten modules and the linked example match the reviewed proof inventory.`
A changed entry such as `transfer_from [entry]` appears by name in the diff.
Inspect that entry with `--expand --explain` and compare its contract against
the previous approved receipt with `--compare`. A change to a module hash
alone calls for a review of the generated guest. The
[inventory checker](../release/proof_inventory.py) reads local outputs.
Always run the actual proofs and replay first. The final command tests
the [standalone reader](../release/tests/linked_replay.py) on a copy.
It requires eight altered bundles to fail for their intended reasons,
then checks that the restored evidence still passes.

For an intentional revision, use `--show` on the inventory checker to print
the candidate separately. Review the diff before updating the checked-in
record. The checker never updates the baseline itself. The record excludes
timestamps, platform compiler binaries and solver witness choices. Keep
the full proof directories for provenance.

## What remains trusted

The two stages have different jobs. Rattle and AnTT check the supported
source projection. The second stage decodes the canonical Wasm and checks
the modeled transition and declared rules with Z3. See the
[proof boundaries](soroban.md#proof-boundaries), [independent kernel checks](tests/compiler_proofs/)
and [testing guide](tests/README.md). The front end, translation and
lifting code, supported host model, upstream prover and solver remain
part of the trust base. The model targets SDK 30.1.0 and host 30.0.1.
Unsupported features, unknown results and timeouts do not establish a proof.

Keep three measures separate. **Proof scope** identifies the obligations
actually checked. **Test coverage** measures executed compiler code.
**Host comparisons** run concrete programs with selected inputs. Even
complete line and function coverage does not prove that the compiler is
correct for every contract. Resource exhaustion, fees, signatures, network
admission and unmodeled external behavior remain outside the local result.
