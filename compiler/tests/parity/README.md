# Soroban language fixtures

Each contract is a Rattle input for the [compiler tests](../parity_cases.rs).
Use these inputs to isolate an SDK feature or inspect how a method declares
its reads, writes and return value. From the repository root, try the following.

```sh
rattle-soroban verify compiler/tests/parity/presence/contract.rt
cargo test --locked --test parity_cases -- --test-threads=1
```

## SDK method inventory

The [method catalog](catalog.txt) and [generated methods](generated.txt)
supply SDK names to compiler tests and the editor. The [SDK types](sdk-types.tsv)
and [public items](surface.tsv) describe the associated types and paths.
For scope and limitations, see the [compatibility guide](../../compatibility.md).

## SDK conversion inventory

The [conversions](extensions/contract.rt), [XDR](xdrparts/contract.rt)
and [storage presence](presence/contract.rt) inputs cover distinct cases.
The [host tests](../host/tests/values/) exercise encoding, rejection of
malformed values and rollback.

## Rust core methods

The [core method list](core.tsv) includes names used for SDK-style code
in the editor. See the [integer tests](../integer_methods/) for widths
and the [Unicode tests](../unicode/) for scalar values.

## Rust collections

The [collection methods](alloc.tsv) support editor completion. The
[queue](ring/contract.rt) and [heap buffers](buffers/contract.rt) show
how to use local collections.

## Callbacks and batch processing

Read the [batching](batching/contract.rt), [indexing](indexing/contract.rt)
and [transforms](transforms/contract.rt) fixtures alongside the
[iterator rules](../../soroban.md#iterators-and-early-exits).

## Storage key encodings

The [records](records/contract.rt) and [event maps](eventmaps/contract.rt)
show how tuple nesting and key types affect storage and event encoding.
The [file import](files/) uses a pinned Rattle module.
