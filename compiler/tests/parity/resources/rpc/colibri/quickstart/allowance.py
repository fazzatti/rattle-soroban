"""Compare applied SEP-41 allowance calls on a disposable protocol-30 Quickstart.

Run with python3 -B allowance.py rust.wasm rattle.wasm.
The node must expose Friendbot and Soroban RPC with Core diagnostic events.
Only the JSON report goes to stdout. Do not reuse these local identities.
Recheck the saved report offline with python3 -B allowance.py --recheck report.json.
This checks consistency with the enclosed XDR. Consensus is outside its scope.
"""

import argparse
import http.client
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from hashlib import sha256
from pathlib import Path

ROOT = Path(__file__).resolve().parents[7]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "examples/sep41"))
from analysis import public_key, require, unique
from artifacts import parts
from receipt_xdr import canonical, fees, measured, raw
from receipts import check_events, footprint, source_auth
from token_model import ORDER, addr, amount, event, fields, init, ledger_keys


PASS = "Standalone Network ; February 2017"
NETWORK = ("--rpc-url", "http://127.0.0.1:18000/soroban/rpc", "--network-passphrase", PASS)
SIDES = ("rust", "rattle")
VALUE = 50_000_001


def request(path, body=None):
    # No proxy, discovery or redirects, including for Friendbot.
    conn = http.client.HTTPConnection("127.0.0.1", 18000, timeout=60)
    try:
        conn.request("GET" if body is None else "POST", path, body, {"Content-Type": "application/json"})
        response = conn.getresponse()
        require(response.status == 200, f"{path} returned HTTP {response.status}")
        return response.read()
    finally:
        conn.close()


def rpc(method, **params):
    payload = canonical(dict(jsonrpc="2.0", id=1, method=method, params=params))
    reply = json.loads(request("/soroban/rpc", payload), object_pairs_hook=unique)
    require(reply.get("id") == 1 and "result" in reply, f"{method} failed: {reply.get('error')}")
    return reply["result"]


def until(read, ready, seconds=60):
    deadline = time.monotonic() + seconds
    while not ready(value := read()):
        require(time.monotonic() < deadline, "timed out waiting for Quickstart ledger ingestion")
        time.sleep(0.5)
    return value


class Cli:
    def __init__(self, directory, offline):
        self.cwd = directory
        self.offline = offline
        self.env = dict(HOME=directory, XDG_CONFIG_HOME=directory, XDG_CACHE_HOME=directory,
                        TMPDIR=directory, PATH=os.defpath, NO_COLOR="1")
        config = Path(directory) / "stellar"
        config.mkdir()
        (config / "config.toml").write_text("[settings]\ndotenv_parent_resolution = false\n")
        binary = ROOT / "target/sdk-tools/bin/stellar"
        if offline and os.environ.get("STELLAR_CLI"):
            binary = Path(os.environ["STELLAR_CLI"])
            require(binary.is_absolute(), "use an absolute path for offline STELLAR_CLI")
        self.cmd = [binary, "--no-cache", "--config-dir", config]

    def run(self, *args, data=b"", signing=False):
        require(not self.offline or args[0] in ("version", "xdr"), "expected offline CLI operation")
        proc = subprocess.run([*self.cmd, *args], input=data, capture_output=True,
                              env=self.env, cwd=self.cwd, timeout=150)
        if proc.returncode:
            error = "" if args[0] == "keys" else proc.stderr.decode(errors="replace")[-900:]
            raise ValueError(f"stellar {args[0]} failed {error}")
        if signing:
            log = re.sub(rb"\x1b\[[0-9;]*m", b"", proc.stderr)
            hashes = re.findall(rb"Signing transaction:\s*([0-9a-f]{64})\b", log)
            require(len(hashes) == 1, "expected exactly one signed invocation")
            return hashes[0].decode()
        return proc.stdout.decode().strip()

    def stream(self, name, payload):
        text = self.run("xdr", "decode", "--type", name, "--input", "stream",
                        "--output", "json", data=payload)
        return [json.loads(line, object_pairs_hook=unique) for line in text.splitlines()]

    def key(self, key):
        return self.run("xdr", "encode", "--type", "LedgerKey", data=canonical(key).encode())

    def account(self, name):
        # No --fund or --secure-store. Only the loopback Friendbot sees the public key.
        self.run("keys", "generate", name)
        address = self.run("keys", "public-key", name)
        require(public_key(address), "invalid generated public key")
        request("/friendbot?addr=" + address)
        key = self.key({"account": {"account_id": address}})
        until(lambda: rpc("getLedgerEntries", keys=[key]), lambda r: r.get("entries"))
        return address


def module_hashes(cli, modules):
    hashes, specs = {}, []
    for side in SIDES:
        wasm = modules[side]
        hashes[side] = sha256(wasm).hexdigest()
        sections, _, pages = parts(wasm)
        require(side == "rattle" or pages == 1, "unexpected Rust memory layout")
        require(sections["contractenvmetav0"] == bytes.fromhex("000000000000001e00000000"),
                "expected a protocol-30 token")
        labels = [e["sc_meta_v0"] for e in cli.stream("ScMetaEntry", sections["contractmetav0"])]
        meta = {e["key"]: e["val"] for e in labels}
        sdk = "rssdkver" if side == "rust" else "sdkcompat"
        require(len(meta) == len(labels) and meta.get(sdk, "").split("#")[0] == "30.1.0",
                f"wrong compiler or SDK provenance for {side}")
        spec = cli.stream("ScSpecEntry", sections["contractspecv0"])
        names = {v["function_v0"]["name"] for v in spec if "function_v0" in v}
        require(names == {"__constructor", *ORDER}, "wrong SEP-41 methods")
        specs.append(sorted(map(canonical, spec)))
    require(len(set(hashes.values())) == 2 and specs[0] == specs[1],
            "expected two distinct modules with identical SEP-41 specifications")
    return hashes


def deploy(cli, modules):
    hashes = module_hashes(cli, {s: p.read_bytes() for s, p in modules.items()})
    cfg = dict(hashes=hashes, owner=cli.account("owner"), spender=cli.account("spender"))
    require(cfg["owner"] != cfg["spender"], "duplicate account")
    for side, path in modules.items():
        cfg[side] = cli.run("contract", "deploy", "--wasm", path, "--optimize=false",
                            "--source", "owner", *NETWORK, "--", "--owner", cfg["owner"])
    return cfg


def approved(expiry):
    return fields(amount=amount(VALUE), live_until_ledger={"u32": expiry})


def snapshot(cli, cfg, keys, result, ledger, expiry, writes):
    latest, entries = result["latestLedger"], result["entries"]
    require(latest >= ledger, "snapshot predates invocation")
    expected = {k for k, (_, name, _) in keys.items() if expiry or name != "approval"}
    require(len(entries) == len(expected) and {r["key"] for r in entries} == expected,
            "unexpected missing or present storage entry")
    records = cli.stream("LedgerEntryData", b"".join(raw(r["xdr"]) for r in entries))
    ttls, modules = {}, {}
    for r, data in zip(entries, records, strict=True):
        side, name, key = keys[r["key"]]
        ttl = r["liveUntilLedgerSeq"]
        require(ttl >= latest, "expired physical entry")
        if name == "code":
            code = data["contract_code"]
            modules[side] = bytes.fromhex(code["code"])
            require(sha256(modules[side]).hexdigest() == code["hash"] == cfg["hashes"][side],
                    "uploaded module changed")
            continue
        if name == "approval":
            require(ttl > expiry, "physical TTL must outlast the logical allowance")
            require(r["lastModifiedLedgerSeq"] == writes[side], "wrong approval write ledger")
            ttls[side] = ttl
            value = approved(expiry)
        else:
            value = init(cfg, side)[name]
        require(data == {"contract_data": dict(key["contract_data"], ext="v0", val=value)},
                f"wrong {side} {name} ledger contents")
    if not expiry:
        # The first snapshot contains both modules and their complete specs.
        require(module_hashes(cli, modules) == cfg["hashes"], "wrong deployment hashes")
    return dict(ledger=latest, approvalLiveUntil=ttls)


def submit(cli, cfg, side, phase, expiry):
    method = "approve" if phase == "approve" else "allowance"
    extra = ["--amount", str(VALUE), "--live-until-ledger", str(expiry)] if phase == "approve" else []
    digest = cli.run("contract", "invoke", "--source", "owner", "--id", cfg[side], "--send=yes",
                     *NETWORK, "--", method, "--from", cfg["owner"], "--spender", cfg["spender"],
                     *extra, signing=True)
    r = until(lambda: rpc("getTransaction", hash=digest), lambda tx: tx["status"] != "NOT_FOUND")
    require(r["txHash"] == digest, "wrong signed invocation hash")
    # Keep only public receipt fields. V4 metadata contains every Core diagnostic.
    return {k: r[k] for k in ("txHash", "status", "ledger", "feeBump", "envelopeXdr",
                               "resultXdr", "resultMetaXdr", "diagnosticEventsXdr") if k in r}


def invocation(cli, cfg, side, phase, turn, expiry, r):
    owner, spender = cfg["owner"], cfg["spender"]
    setup = phase == "approve"
    method = "approve" if setup else "allowance"
    args = [addr(owner), addr(spender)]
    if setup:
        args += [amount(VALUE), {"u32": expiry}]
    ledger, digest = r["ledger"], r["txHash"]
    require(r["status"] == "SUCCESS" and r["feeBump"] is False,
            f"not an applied standalone transaction {digest}")
    if expiry:
        require(ledger > expiry if phase == "expired" else ledger < expiry, "wrong allowance window")

    # One Ed25519 signature occupies 76 trailing bytes including count, hint and length.
    data = raw(r["envelopeXdr"])
    envelope, = cli.stream("TransactionEnvelope", data)
    require(len(envelope["tx"]["signatures"]) == 1 and data[-68:-64] == (64).to_bytes(4, "big")
            and sha256(sha256(PASS.encode()).digest() + data[:-76]).hexdigest() == digest,
            "envelope does not match signed standalone hash")
    tx = envelope["tx"]["tx"]
    op, = tx["operations"]
    require(tx["source_account"] == owner and op["source_account"] is None, "wrong source")
    fn = op["body"]["invoke_host_function"]
    call = dict(contract_address=cfg[side], function_name=method, args=args)
    require(fn["host_function"] == {"invoke_contract": call}, "unexpected invocation")
    source_auth(fn["auth"], {"contract_fn": call} if setup else None)
    footprint(tx["ext"]["v1"]["resources"]["footprint"], cfg, side,
              ["instance", "code"] + ([] if setup else ["approval"]), ["approval"] if setup else [])
    result, = cli.stream("TransactionResult", raw(r["resultXdr"]))
    success, = result["result"]["tx_success"]
    require("success" in success["op_inner"]["invoke_host_function"], "wrong operation result")
    meta, = cli.stream("TransactionMeta", raw(r["resultMetaXdr"]))
    v4 = meta["v4"]
    applied, = v4["operations"]
    events = [event("approve", [owner, spender], approved(expiry))] if setup else []
    check_events(applied["events"], cfg, side, events)
    require(setup or not applied["changes"], "getter changed state")
    value = v4["soroban_meta"]["return_value"]
    require(value == ("void" if setup else amount(VALUE if phase == "live" else 0)), "wrong result")
    counters = measured(v4["diagnostic_events"])
    fee = fees(int(result["fee_charged"]), v4["soroban_meta"]["ext"]["v1"], tx)
    if "diagnosticEventsXdr" in r:
        diagnostics = cli.stream("DiagnosticEvent", b"".join(map(raw, r["diagnosticEventsXdr"])))
        require(diagnostics == v4["diagnostic_events"], "diagnostics disagree with transaction metadata")
    return dict(side=side, phase=phase, round=turn, hash=digest, ledger=ledger, result=value,
                sequence=int(tx["seq_num"]), resourceFee=fee["resourceFee"],
                cpu_insn=counters["cpu_insn"], mem_byte=counters["mem_byte"])


def benchmark(cli, modules, rounds, saved):
    # Both modes follow the same schedule and recompute every row from XDR.
    # A missing offline record is always an error, never a live fallback.
    version = cli.run("version", "--only-version")
    require(version == "30.1.0", "expected Stellar CLI 30.1.0")
    require(type(rounds) is int and 2 <= rounds <= 10, "invalid round count")
    evidence = saved["evidence"] if cli.offline else {}
    network = evidence["getNetwork"] if cli.offline else rpc("getNetwork")
    require(network["passphrase"] == PASS and network["protocolVersion"] == 30, "wrong Quickstart network")
    cfg = saved["deployments"] if cli.offline else deploy(cli, modules)
    require(public_key(cfg["owner"]) and public_key(cfg["spender"]) and cfg["owner"] != cfg["spender"],
            "invalid account roles")
    require(all(re.fullmatch("C[A-Z2-7]{55}", cfg[s]) for s in SIDES)
            and len({cfg[s] for s in SIDES}) == 2, "expected two deployments")
    names = ("instance", "owner", "code", "approval")
    keys = {cli.key(k): (s, n, k) for s in SIDES for n, k in zip(names, ledger_keys(cfg, s, names))}
    rows, snapshots, totals = [], {}, {}
    receipts, states, writes, sequence = [], {}, {}, []

    def collect(side, phase, turn, expiry):
        receipt = (evidence["getTransaction"][len(receipts)] if cli.offline
                   else submit(cli, cfg, side, phase, expiry))
        row = invocation(cli, cfg, side, phase, turn, expiry, receipt)
        if sequence:
            require(row["sequence"] == sequence[-1] + 1, "nonconsecutive owner sequence")
        require(row["ledger"] >= (receipts[-1]["ledger"] if receipts else 1), "out of order calls")
        sequence.append(row["sequence"])
        receipts.append(receipt)
        return row

    def observe(phase, expiry):
        state = (evidence["getLedgerEntries"][phase] if cli.offline
                 else rpc("getLedgerEntries", keys=list(keys)))
        states[phase] = state
        snapshots[phase] = snapshot(cli, cfg, keys, state, receipts[-1]["ledger"], expiry, writes)

    def sample(phase, expiry=None):
        print(f"{'Checking' if cli.offline else 'Measuring'} {phase} allowance", file=sys.stderr, flush=True)
        start = len(rows)
        for turn in range(rounds):
            offset = turn % len(SIDES)
            for side in SIDES[offset:] + SIDES[:offset]:
                rows.append(collect(side, phase, turn + 1, expiry))
        observe(phase, expiry)
        totals[phase] = {s: {k: sum(r[k] for r in rows[start:] if r["side"] == s)
                             for k in ("resourceFee", "cpu_insn", "mem_byte")} for s in SIDES}

    def latest():
        return rpc("getLatestLedger")["sequence"]

    sample("missing")
    basis = evidence["expiryBasis"] if cli.offline else latest()
    expiry = basis + 6 + 3 * len(SIDES) * (rounds + 1)
    approvals = [collect(s, "approve", 0, expiry) for s in SIDES]
    require(snapshots["missing"]["ledger"] <= basis < approvals[0]["ledger"], "incorrect expiry basis")
    writes.update({a["side"]: a["ledger"] for a in approvals})
    observe("approved", expiry)
    sample("live", expiry)
    if not cli.offline:
        until(latest, lambda n: n > expiry, 90 + 8 * max(0, expiry - latest()))
    sample("expired", expiry)
    require(snapshots["approved"]["approvalLiveUntil"] == snapshots["live"]["approvalLiveUntil"]
            == snapshots["expired"]["approvalLiveUntil"], "allowance lifetime changed")
    require(len({r["hash"] for r in approvals + rows}) == len(approvals) + len(rows), "repeated receipt")
    capture = dict(getNetwork={k: network[k] for k in ("passphrase", "protocolVersion")},
                   expiryBasis=basis, getTransaction=receipts, getLedgerEntries=states)
    report = dict(network=PASS, protocol=30, cli=version, deployments=cfg, rounds=rounds, expiry=expiry,
                  snapshots=snapshots, approvals=approvals, getters=rows, getterTotals=totals,
                  evidence=capture)
    if cli.offline:
        require(canonical(report) == canonical(saved), "saved report differs from recomputed observations")
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for side in SIDES:
        parser.add_argument(side, type=Path, nargs="?")
    parser.add_argument("--rounds", type=int, choices=range(2, 11), help="default 3")
    parser.add_argument("--recheck", type=Path, help="reproduce a saved report with the offline XDR CLI")
    options = parser.parse_args()
    paths = {s: getattr(options, s) for s in SIDES}
    if options.recheck:
        if any(paths.values()) or options.rounds:
            parser.error("--recheck takes no modules or round count")
        saved = json.loads(options.recheck.read_text(encoding="utf-8"), object_pairs_hook=unique)
        inputs, rounds = None, saved["rounds"]
    else:
        if not all(paths.values()):
            parser.error("supply Rust and Rattle modules, or --recheck REPORT")
        inputs = {s: path.resolve(strict=True) for s, path in paths.items()}
        saved, rounds = None, options.rounds or 3
    with tempfile.TemporaryDirectory(prefix="allowance-") as directory:
        print(json.dumps(benchmark(Cli(directory, bool(options.recheck)), inputs, rounds, saved), indent=2))
