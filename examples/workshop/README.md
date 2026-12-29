# Verification examples for a workshop

The organizer runs a poll and accepts seat reservations. A separate
contract checks attendance. Each example runs locally. You need the
[0.4.0 compiler](../../README.md#quick-start) on your path. The commands
below run from this directory and do not submit transactions.

## Share rules between methods

In [the poll](poll.rt), `vote` and `retract` call the Soroban SDK's
`voter.require_auth()` and check the closing ledger. They have different
effects. A vote stores a Boolean and publishes the choice. A retraction
removes the entry and publishes the voter.

Here is the Rattle specification for `retract`.

```rust
apply { own_ballot(voter) }
apply { while_open }
ensures { !Ballot.has(voter) }
emits { Retracted(voter) }
```

Both names refer to `conditions` groups declared in the contract.
`own_ballot` requires the authorization request and limits writes to
the voter's ballot. `while_open` bounds reads, specifies the first
contract error at or after the deadline and asks for examples on the
last open ledger and the first closed ledger. Rattle checks the groups
separately for each method. The `cover` cases use a deadline of 500.
The other clauses still cover arbitrary deadlines in the model.

Compare the [version with inline rules](inline-poll.rt) with the version
that uses groups. Save the original proof in a fresh directory.

```sh
work=$(mktemp -d)
rattle-soroban verify inline-poll.rt --smt-dir "$work/baseline"
rattle-soroban verify poll.rt --compare "$work/baseline/receipt.json" --expand --explain
```

Look for `Previous guarantees retained`. Both versions checked 31
obligations and nine modeled cases with the same Wasm in the CPU build.

To see why the comparison matters, copy `poll.rt` to `$work/edited.rt`
and remove the entire `cover { at_close: ... }` clause in the copy.
The first command should succeed. The second should report a lost
`at_close` case in `vote`.

```sh
rattle-soroban verify "$work/edited.rt"
rattle-soroban verify "$work/edited.rt" --compare "$work/baseline/receipt.json"
```

Try a separate edit to the body of `vote`. Publishing `!choice` in the
event while storing `choice` violates the `emits` clause. The stored value
alone cannot establish that the event was correct.

## Check the total when a booking changes

[Bookings](bookings.rt) stores a count for each guest and maintains a
running total. A new reservation replaces that guest's previous count.
The constructor must establish the invariant, and successful updates
and cancellations must preserve it.

```rust
invariant { Reserved == sum(Seats) }
```

The verifier accounts for the changed keys. The contract does not scan
the guest list. The `reserved` getter uses `renews` to require a TTL
extension request for a present key. The host may leave an existing
deadline unchanged.

```sh
rattle-soroban verify bookings.rt --explain
cp bookings.rt "$work/overcount.rt"
```

In the copy, change `total - previous + count` to `total + count`.
The next verification should fail. The replay should reproduce that
failure. Run the commands individually in the same shell.

```sh
rattle-soroban verify "$work/overcount.rt" --counterexample "$work/count.json"
rattle-soroban replay-case "$work/overcount.rt" "$work/count.json"
```

For example, a guest who changes a booking from two seats to three
would leave the total at five if no other seats were booked. The solver
can find a different example.

## Name replies from contract calls

[Attendance](attendance.rt) calls `has` on the registration list and
the check-in list supplied by the caller. The contract names the replies
so the rule can say which inputs the result depends on.

```rust
ensures { result == (response(registered) && response(checked_in)) }
```

```sh
rattle-soroban verify attendance.rt --explain
```

The proof includes a registered guest who missed check-in and a walk-in
who was absent from the roster. It checks the requests and the use of
symbolic replies. The lists' implementations and the choice of trusted
addresses need separate review.

These are examples of selected contract properties. The poll exposes
votes publicly. The booking example bounds each reservation and has no
room-wide capacity limit. See [proof boundaries](../../compiler/soroban.md#proof-boundaries)
for the host, authorization, storage and resource assumptions.
