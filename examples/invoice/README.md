# Pay-once invoices

[`invoice.rt`](invoice.rt) records a merchant, a payment asset and a table of invoices. Each invoice has an ID, a payer, a positive amount, an expiry timestamp and a status. The [deployment script](deploy.sh) uses the signing identity as merchant and Testnet XLM as the asset.

The persistent key `DataKey::Invoices(id)` holds a typed `Invoice` record.
The payment path calls `token::TokenClient` for the transfer. If the transfer
fails, the host rolls back the status change.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build invoice.rt --smt-dir "$work/invoice" -o "$work/invoice.wasm"
rattle-soroban verify "$work/invoice/spec.json" "$work/invoice.wasm"
```

## Deploy to Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first.
The invoice table starts empty.

```sh
id=$(bash deploy.sh alice)
```

The merchant calls `create` with a new ID, a payer address, an amount in
base units and an expiry timestamp. The designated payer signs `pay`. Use
`get` with that ID to read the status. A second payment must fail. To check
cancellation, create a second invoice and have the merchant sign `cancel`.
