"""Decode protocol-30 getTransaction results offline with Stellar CLI 30 XDR.

One decoder invocation per XDR type. Validate the envelope, result and the
independent diagnostic/event arrays before admitting a row to the comparison.
"""

import base64
import hashlib
import json
import os
import subprocess

from analysis import require, unique, validate_metrics


PASS = "Test SDF Network ; September 2015"
NETWORK_ID = hashlib.sha256(PASS.encode()).digest()
COUNTERS = set("""
    cpu_insn mem_byte read_entry write_entry ledger_read_byte ledger_write_byte
    read_key_byte write_key_byte read_data_byte write_data_byte read_code_byte
    write_code_byte emit_event emit_event_byte invoke_time_nsecs max_rw_key_byte
    max_rw_data_byte max_rw_code_byte max_emit_event_byte
""".split())


def read(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique)


def canonical(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True)


def raw(s):
    data = base64.b64decode(s, validate=True)
    require(base64.b64encode(data).decode("ascii") == s and len(data) % 4 == 0, "noncanonical XDR")
    return data


def decode(kind, encoded):
    encoded = list(encoded)
    if not encoded:
        return []
    data = b"".join(map(raw, encoded))
    cli = os.environ.get("STELLAR_CLI", "stellar")
    proc = subprocess.run([cli, "--no-cache", "xdr", "decode", "--input", "stream",
                           "--type", kind, "--output", "json"], input=data, capture_output=True)
    require(proc.returncode == 0, f"could not decode {kind}: {proc.stderr[-300:]!r}")
    decoded = [json.loads(s, object_pairs_hook=unique) for s in proc.stdout.splitlines()]
    require(len(decoded) == len(encoded), f"bad {kind} record count")
    return decoded


def require_hash(receipt, envelope):
    # Each prepared transaction has one Ed25519 signature. In this specific
    # XDR layout the final 76 bytes are the signature array, hint and value.
    # The preceding bytes include ENVELOPE_TYPE_TX, as does the signed payload.
    data = raw(receipt["envelopeXdr"])
    require(set(envelope) == {"tx"} and len(envelope["tx"]["signatures"]) == 1
            and data[:4] == (2).to_bytes(4, "big")
            and data[-76:-72] == (1).to_bytes(4, "big")
            and data[-68:-64] == (64).to_bytes(4, "big"), "unexpected envelope structure")
    require(hashlib.sha256(NETWORK_ID + data[:-76]).hexdigest() == receipt["txHash"],
            "envelope does not match Testnet transaction hash")


def measured(diagnostics):
    counters = {}
    for row in diagnostics:
        event = row["event"]
        v0 = event["body"]["v0"]
        topics = v0["topics"]
        if topics[:1] != [{"symbol": "core_metrics"}] or event["contract_id"] is not None:
            continue
        require(len(topics) == 2 and event["type"] == "diagnostic" and
                row["in_successful_contract_call"] is True, "unexpected Core metric source")
        key = topics[1]["symbol"]
        require(key not in counters and set(v0["data"]) == {"u64"}, "duplicate or invalid Core counter")
        counters[key] = int(v0["data"]["u64"])
    require(set(counters) == COUNTERS, f"Core counter mismatch {sorted(set(counters) ^ COUNTERS)}")
    require(counters["cpu_insn"] > 0 and counters["mem_byte"] > 0, "no execution measurements")
    return counters


def fees(charged, detail, tx):
    """Stroops charged after refund. Rent is a subset of the second component."""
    fixed = int(detail["total_non_refundable_resource_fee_charged"])
    variable = int(detail["total_refundable_resource_fee_charged"])
    rent = int(detail["rent_fee_charged"])
    resource = fixed + variable
    bid = int(tx["ext"]["v1"]["resource_fee"])
    ceiling = tx["fee"] - bid
    require(0 <= rent <= variable and 0 <= charged - resource <= ceiling and
            0 <= resource <= bid, "inconsistent fee components")
    return dict(feeCharged=charged, resourceFee=resource, inclusionFee=charged - resource,
                rentFee=rent, refundableFee=variable, nonRefundableFee=fixed,
                budgetResourceFee=bid, budgetInclusionFee=ceiling)


def unpack(receipts):
    def column(kind, key):
        return decode(kind, (r[key] for r in receipts))

    envelopes = column("TransactionEnvelope", "envelopeXdr")
    results = column("TransactionResult", "resultXdr")
    metas = column("TransactionMeta", "resultMetaXdr")
    diagnostics = iter(decode("DiagnosticEvent", (s for r in receipts for s in r["diagnosticEventsXdr"])))
    events = iter(decode("ContractEvent", (s for r in receipts for a in r["events"]["contractEventsXdr"] for s in a)))
    for r, env, result, meta in zip(receipts, envelopes, results, metas, strict=True):
        require(r["status"] == "SUCCESS" and r["feeBump"] is False and r["ledger"] > 0
                and r["oldestLedger"] <= r["ledger"] <= r["latestLedger"], "invalid receipt")
        require_hash(r, env)
        tx = env["tx"]["tx"]
        m = meta["v4"]
        ops = result["result"]["tx_success"]
        require(len(tx["operations"]) == len(ops) == len(m["operations"]) == 1
                and tx["operations"][0]["source_account"] is None
                and "success" in ops[0]["op_inner"]["invoke_host_function"], "unexpected applied operation")
        op = m["operations"][0]
        require(m["diagnostic_events"] == [next(diagnostics) for _ in r["diagnosticEventsXdr"]],
                "RPC diagnostics disagree with V4 metadata")
        groups = r["events"]["contractEventsXdr"]
        require(len(groups) == 1 and op["events"] == [next(events) for _ in groups[0]],
                "RPC contract events disagree with V4 metadata")
        resources = tx["ext"]["v1"]["resources"]
        fp = resources["footprint"]
        soroban = m["soroban_meta"]
        metrics = measured(m["diagnostic_events"])
        metrics.update(fees(int(result["fee_charged"]), soroban["ext"]["v1"], tx))
        metrics.update(budgetInstructions=resources["instructions"],
                       budgetDiskReadBytes=resources["disk_read_bytes"],
                       budgetWriteBytes=resources["write_bytes"],
                       footprintReadOnly=len(fp["read_only"]), footprintReadWrite=len(fp["read_write"]),
                       transactionBytes=len(raw(r["envelopeXdr"])))
        validate_metrics(metrics)
        require(metrics["ledger_write_byte"] <= metrics["budgetWriteBytes"] and
                metrics["ledger_read_byte"] <= metrics["budgetDiskReadBytes"], "I/O exceeds declared limits")
        require(metrics["emit_event"] == len(op["events"]), "event count mismatch")
        yield dict(hash=r["txHash"], ledger=r["ledger"], createdAt=int(r["createdAt"]),
                   signer=tx["source_account"], sequence=int(tx["seq_num"]), metrics=metrics,
                   explorer=f"https://stellar.expert/explorer/testnet/tx/{r['txHash']}"), (
            tx["operations"][0]["body"]["invoke_host_function"], fp, soroban["return_value"], op
        )
