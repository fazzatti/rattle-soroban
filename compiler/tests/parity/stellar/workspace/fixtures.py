"""Serialize the published example inputs without compiling the upstream test."""
from pathlib import Path
import hashlib
import re
import sys


def body(source, name):
    start = f"fn {name}("
    if source.count(start) != 1:
        raise ValueError(f"missing or duplicate fixture {name}")
    return source.split(start, 1)[1].split("\n}", 1)[0]


def fields(source, name, order):
    # Same fixed-width, big-endian serialization as tests/stellar/verifier.rs.
    # Require every published decimal literal exactly once.
    literals = re.findall(r'let (\w+) = "([0-9]+)";', body(source, name))
    if sorted(key for key, _ in literals) != sorted(order):
        raise ValueError(f"unexpected fields in {name}")
    values = dict(literals)
    return b"".join(int(values[key]).to_bytes(48, "big") for key in order)


def octets(source, name, size):
    parts = re.findall(r"0x([0-9a-fA-F]{2})\b", body(source, name))
    if len(parts) != size:
        raise ValueError(f"expected {size} input octets in {name}")
    return bytes.fromhex("".join(parts))


def fixtures(path):
    digest = next(
        line.split()[0]
        for line in Path(__file__).with_name("SHA256SUMS").read_text().splitlines()
        if line.split()[1] == "privacy-pools/contract/src/test.rs"
    )
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError("unexpected upstream privacy pool fixtures")
    source = data.decode()
    key = fields(source, "init_vk", [
        "alphax", "alphay",
        "betax2", "betax1", "betay2", "betay1",
        "gammax2", "gammax1", "gammay2", "gammay1",
        "deltax2", "deltax1", "deltay2", "deltay1",
        "ic0x", "ic0y", "ic1x", "ic1y", "ic2x", "ic2y",
        "ic3x", "ic3y", "ic4x", "ic4y",
    ])
    proof = fields(source, "init_proof", [
        "pi_ax", "pi_ay", "pi_bx2", "pi_bx1", "pi_by2", "pi_by1", "pi_cx", "pi_cy",
    ])
    signals = octets(source, "init_pub_signals", 128)
    rejected = octets(source, "init_erronous_pub_signals", 128)
    deposit = octets(source, "test_deposit_and_withdraw_correct_proof", 64)
    if deposit[32:] != signals[96:] or rejected[96:] != signals[96:]:
        raise ValueError("fixture association roots disagree")
    if rejected[64:96] == signals[64:96]:
        raise ValueError("wrong-root control needs a different tree root")
    # The zk library frames each variable-length list with its u32 count.
    return {
        "key": key[:672] + (5).to_bytes(4, "big") + key[672:],
        "proof": proof,
        "signals": (4).to_bytes(4, "big") + signals,
        "rejected": (4).to_bytes(4, "big") + rejected,
        "leaf": deposit[:32],
    }


if __name__ == "__main__":
    values = fixtures(Path(sys.argv[1]))
    directory = Path(sys.argv[2])
    directory.mkdir()
    for key, value in values.items():
        (directory / f"{key}.bin").write_bytes(value)
