# Pay-once invoices

[`invoice.rt`](invoice.rt) records a merchant, a payment asset and a table of invoices. Each invoice has an ID, a payer, a positive amount, an expiry timestamp and a status. The [script](testnet.sh) uses the admin as the merchant, Alice as the payer and Testnet XLM as the asset.

The persistent key `DataKey::Invoices(id)` holds a typed `Invoice` record.
The payment path calls `token::TokenClient` for the transfer. If the transfer
fails, the host rolls back the status change.

## Build locally

Follow the [requirements](../README.md#requirements) and start at the repository root.

```sh
cd examples/invoice
make build
```

The compiler verifies the contract and writes `out/invoice.wasm`.

## Pay one and cancel another

Follow the [Testnet setup](../README.md#deploy-to-testnet).

```sh
make deploy
make verify-deployed
make create
make get
make pay
make get
make create ID=2
make cancel ID=2
make get ID=2
```

Invoice 1 starts open. Alice pays the merchant `10000000` stroops, or one Testnet XLM. The merchant cancels invoice 2 before payment. The status codes are `0` for open, `1` for paid, `2` for cancelled and `3` for expired.

A second `make pay` on invoice 1 fails with `Closed` (contract error 3). The same error applies to `make pay ID=2`. The transfer and status change are atomic. The [host tests](../../compiler/tests/host/tests/payments/) also exercise missing authorization and failed transfers.

Use `make create ID=3 AMOUNT=2500000` for a new quarter-XLM invoice. The default deadline is 24 hours after creation of the request. `get` reports expiry at the ledger timestamp boundary without changing storage.
