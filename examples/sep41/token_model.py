"""Independent model for this fixed-issuance, three-account Testnet workload."""

import base64
import binascii
from dataclasses import dataclass

from analysis import ROUNDS, SIDES, public_key, require


ISSUE = 1_000_000_000_000
NAME = "SEP-41 Test Units"
SYMBOL = "TST41"
ORDER = ("balance", "approve", "allowance", "transfer", "transfer_from",
         "burn", "burn_from", "decimals", "name", "symbol")


def addr(s):
    return {"address": s}


def sym(s):
    return {"symbol": s}


def amount(n):
    return {"i128": str(n)}


def fields(**values):
    return {"map": [{"key": sym(k), "val": v} for k, v in sorted(values.items())]}


def muxed(recipient, number):
    require(public_key(recipient), "invalid recipient")
    key = base64.b32decode(recipient)[1:33]
    body = bytes([12 << 3]) + key + number.to_bytes(8, "big")
    checksum = binascii.crc_hqx(body, 0).to_bytes(2, "little")
    return base64.b32encode(body + checksum).decode().rstrip("=")


def data_key(cfg, side, field):
    if field == "instance":
        key = "ledger_key_contract_instance"
    elif field == "approval":
        key = {"vec": [sym("Allowance"), fields(owner=addr(cfg["owner"]), spender=addr(cfg["spender"]))]}
    else:
        require(field in ("owner", "recipient"), "unknown balance field")
        key = {"vec": [sym("Balance"), addr(cfg[field])]}
    return {"contract": cfg[side], "key": key,
            "durability": "temporary" if field == "approval" else "persistent"}


def ledger_keys(cfg, side, names):
    keys = []
    for name in names:
        if name == "code":
            keys.append({"contract_code": {"hash": cfg["hashes"][side]}})
        else:
            keys.append({"contract_data": data_key(cfg, side, name)})
    return keys


def event(topic, addresses, data):
    return {"topics": [sym(topic), *map(addr, addresses)], "data": data}


@dataclass
class Step:
    method: str
    side: str
    turn: int
    signer: str
    args: list
    result: object
    events: list
    writes: dict
    reads: list

    @property
    def slug(self):
        return f"{self.turn:02}-{self.method}-{self.side}"

    @property
    def authorized(self):
        return self.method in ("approve", "transfer", "transfer_from", "burn", "burn_from")

    def info(self, cfg):
        return {"method": self.method, "side": self.side, "round": self.turn,
                "args": [str(next(iter(a.values()))) for a in self.args],
                "contract": cfg[self.side], "signer": self.signer}


def init(cfg, side):
    """Expected instance and persistent owner balance just after construction."""
    meta = fields(decimals={"u32": 7}, name={"string": NAME}, symbol={"string": SYMBOL})
    return {
        "instance": {"contract_instance": {
            "executable": {"wasm": cfg["hashes"][side]},
            "storage": [{"key": {"vec": [sym("Meta")]}, "val": meta}],
        }},
        "owner": amount(ISSUE),
    }


def trial(cfg, *, wide=False):
    """Generate expected calls, payouts, and exact writes independently of signed XDR."""
    owner, recipient, spender = (cfg[k] for k in ("owner", "recipient", "spender"))
    require(len({owner, recipient, spender}) == 3 and
            all(map(public_key, [owner, recipient, spender])), "invalid account roles")
    expiry = {"u32": cfg["expiry"]}
    for r in ROUNDS:
        # Closed-form prior state, independent of the previous return values.
        count = r - 1
        prior = ISSUE - (18_000_000 * count + 2 * count * r)
        received = 15_000_000 * count + count * r
        direct, delegated = 10_000_000 + r, 5_000_000 + r
        burn, delegated_burn = 2_000_000 + r, 1_000_000 + r
        approval = (1 << 127) - r if wide else 50_000_000 + r
        ident = 4100 + r if r in (2, 3, 6, 7, 10) else None
        if wide and ident is not None:
            ident = (1 << 64) - (r - 1)
        dest = muxed(recipient, ident) if ident else recipient

        def allowance(n):
            return fields(amount=amount(n), live_until_ledger=expiry)

        def pair(method, args=None, result="void", events=None, writes=None, reads=None):
            signer = spender if method in ("transfer_from", "burn_from") else owner
            for side in SIDES if r % 2 else reversed(SIDES):
                yield Step(method, side, r, signer, args or [], result, events or [],
                           writes or {}, ["instance", "code", *(reads or [])])

        yield from pair("balance", [addr(owner)], amount(prior), reads=["owner"])
        yield from pair("approve", [addr(owner), addr(spender), amount(approval), expiry],
                        events=[event("approve", [owner, spender], allowance(approval))],
                        writes={"approval": allowance(approval)})
        yield from pair("allowance", [addr(owner), addr(spender)], amount(approval), reads=["approval"])
        transfer_event = fields(amount=amount(direct), to_muxed_id={"u64": str(ident)}) if ident else amount(direct)
        prior -= direct
        received += direct
        yield from pair("transfer", [addr(owner), addr(dest), amount(direct)],
                        events=[event("transfer", [owner, recipient], transfer_event)],
                        writes={"owner": amount(prior), "recipient": amount(received)})
        prior -= delegated
        received += delegated
        approval -= delegated
        yield from pair("transfer_from", [addr(spender), addr(owner), addr(recipient), amount(delegated)],
                        events=[event("transfer", [owner, recipient], amount(delegated))],
                        writes={"approval": allowance(approval), "owner": amount(prior),
                                "recipient": amount(received)})
        prior -= burn
        yield from pair("burn", [addr(owner), amount(burn)],
                        events=[event("burn", [owner], fields(amount=amount(burn)))],
                        writes={"owner": amount(prior)})
        prior -= delegated_burn
        approval -= delegated_burn
        yield from pair("burn_from", [addr(spender), addr(owner), amount(delegated_burn)],
                        events=[event("burn", [owner], fields(amount=amount(delegated_burn)))],
                        writes={"approval": allowance(approval), "owner": amount(prior)})
        yield from pair("decimals", result={"u32": 7})
        yield from pair("name", result={"string": NAME})
        yield from pair("symbol", result={"string": SYMBOL})
