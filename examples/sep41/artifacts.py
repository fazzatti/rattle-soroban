"""Check the SEP-41 interface from a verified local build or deployed ledger XDR."""

import argparse
import hashlib
import json
import tomllib
from collections import defaultdict
from pathlib import Path

from analysis import SIDES, require
from receipt_xdr import canonical, decode, read
from token_model import ORDER


def integer(data, i):
    result = 0
    for shift in range(0, 35, 7):
        b = data[i]
        result |= (b & 127) << shift
        i += 1
        if b < 128:
            return result, i
    raise ValueError("invalid Wasm length")


def parts(data):
    require(data[:8] == b"\0asm\x01\0\0\0", "expected a WebAssembly module")
    pos, memory, code_size = 8, [], 0
    sections = defaultdict(bytes)
    while pos < len(data):
        kind = data[pos]
        size, start = integer(data, pos + 1)
        pos = start + size
        require(pos <= len(data), "truncated section")
        if kind == 0:
            n, i = integer(data, start)
            require(i + n <= pos, "truncated section name")
            sections[data[i:i+n].decode()] += data[i+n:pos]
        elif kind == 5:
            count, i = integer(data, start)
            for _ in range(count):
                flags, i = integer(data, i)
                require(flags in (0, 1), "expected ordinary wasm32 memory")
                minimum, i = integer(data, i)
                memory.append(minimum)
                if flags:
                    _, i = integer(data, i)
            require(i == pos, "unexpected memory descriptor")
        elif kind == 10:
            code_size += size
    require(memory in ([0], [1]) and code_size > 0, "expected one wasm32 memory starting at 0 or 1 pages")
    return sections, code_size, memory[0]


def section(kind, payload):
    # A custom section is an XDR stream containing multiple entries.
    import os
    import subprocess
    cmd = [os.environ.get("STELLAR_CLI", "stellar"), "--no-cache", "xdr", "decode",
           "--input", "stream", "--type", kind, "--output", "json"]
    result = subprocess.run(cmd, input=payload, capture_output=True, check=True)
    return list(map(json.loads, result.stdout.splitlines()))


def describe(side, cfg, code):
    digest = hashlib.sha256(code).hexdigest()
    require(cfg["hashes"][side] == digest and len(code) == cfg["sizes"][side], "different module")
    sections, size, pages = parts(code)
    require(side == "rattle" or pages == 1, "unexpected Rust memory layout")
    require(sections["contractenvmetav0"] == bytes.fromhex("000000000000001e00000000"),
            "expected protocol 30")
    entries = section("ScMetaEntry", sections["contractmetav0"])
    meta = {e["sc_meta_v0"]["key"]: e["sc_meta_v0"]["val"] for e in entries}
    require(len(entries) == len(meta), "duplicate metadata")
    require(meta["description"] == "Fixed issuance for SEP-41 Testnet comparisons.", "description missing")
    if side == "rattle":
        manifest = Path(__file__).resolve().parents[2] / "compiler" / "Cargo.toml"
        version = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]["version"]
        require(meta["rattlever"] == version and meta["sdkcompat"] == "30.1.0",
                f"expected Rattle {version} and SDK 30.1.0. Use the original checkout for archived runs")
    else:
        require(meta["rsver"] == "1.96.0" and meta["rssdkver"].split("#")[0] == "30.1.0"
                and meta["cliver"].split("#")[0] == "30.1.0", "reference toolchain changed")
    spec = sorted(section("ScSpecEntry", sections["contractspecv0"]), key=canonical)
    info = dict(contract=cfg[side], sha256=digest, bytes=len(code), initialPages=pages, codePayload=size,
                sectionPayloadBytes={k: len(v) for k, v in sections.items()}, metadata=meta)
    return spec, info


def interface(specs):
    require(specs["rust"] == specs["rattle"], "ABI, event, error or documentation mismatch")
    spec = specs["rattle"]
    functions = {x["function_v0"]["name"]: x["function_v0"] for x in spec if "function_v0" in x}
    events = {x["event_v0"]["name"]: x["event_v0"] for x in spec if "event_v0" in x}
    errors, = [x["udt_error_enum_v0"] for x in spec if "udt_error_enum_v0" in x]
    require(set(functions) == {"__constructor", *ORDER} and len(spec) == 17 and len(events) == 5
            and len(errors["cases"]) == 15, "incomplete interface")
    require(all(x["doc"] for x in [*functions.values(), *events.values(), *errors["cases"]]),
            "missing public documentation")
    return spec, functions, events, errors


def check_build(directory, goal):
    proof = directory / "proof"
    spec_path = proof / "spec.json"
    model, = read(spec_path)
    require(model["typed"] == Path(__file__).with_name("token.rt").read_text(encoding="utf-8")
            and model.get("optimization", "cpu") == goal, "different source or optimization")
    manifest = read(proof / "queries.json")
    modules = {"rust": (directory / "rust" / "sep41_oz.wasm").read_bytes(),
               "rattle": (directory / "rattle.wasm").read_bytes()}
    hashes = {k: hashlib.sha256(v).hexdigest() for k, v in modules.items()}
    require(manifest["wasm_sha256"] == hashes["rattle"]
            and manifest["spec_sha256"] == hashlib.sha256(spec_path.read_bytes()).hexdigest(),
            "proof manifest does not match this build")
    queries = {f"{name}.smt2" for name in ("__constructor", *ORDER)}
    require(set(manifest["queries"]) == queries == {p.name for p in proof.glob("*.smt2")},
            "expected one query per export")
    for name in queries:
        require(hashlib.sha256((proof / name).read_bytes()).hexdigest() == manifest["queries"][name],
                f"different query for {name}")
    cfg = dict(rust=None, rattle=None, hashes=hashes, sizes={k: len(v) for k, v in modules.items()})
    specs, info = {}, {}
    for side in SIDES:
        specs[side], info[side] = describe(side, cfg, modules[side])
    interface(specs)
    require(info["rattle"]["initialPages"] == {"cpu": 1, "memory": 0}[goal], "wrong initial pages")
    print(f"Verified {goal} build {hashes['rattle']} with 17 matching entries and 11 queries")


def inspect(directory):
    cfg = read(directory / "settings.json")
    ledger = read(directory / "final-ledger.json")
    entries = decode("LedgerEntryData", (e["xdr"] for e in ledger["entries"]))
    code = {e["contract_code"]["hash"]: bytes.fromhex(e["contract_code"]["code"])
            for e in entries if "contract_code" in e}
    require(len(code) == 2, "expected both Wasm modules")
    specs, info = {}, {}
    for side in SIDES:
        data = code[cfg["hashes"][side]]
        specs[side], info[side] = describe(side, cfg, data)
        path = directory / f"{side}.wasm"
        if path.exists():
            require(path.read_bytes() == data, "previous extraction differs")
        else:
            path.write_bytes(data)
    spec, functions, events, errors = interface(specs)
    for filename, doc in (("metadata.json", info), ("spec.json", spec)):
        (directory / filename).write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")
    text = ["# Deployed contract documentation", "",
            "Both modules expose the same 17 decoded specification entries after sorting. "
            "This page reproduces the documentation in the deployed Wasm files.", ""]
    for side in SIDES:
        text.extend(["## " + ("OpenZeppelin Rust" if side == "rust" else "Rattle"), "",
                     f"[{cfg[side]}](https://stellar.expert/explorer/testnet/contract/{cfg[side]})", ""])
        text.extend(f"- **{k}**  \u0060{v}\u0060" for k, v in info[side]["metadata"].items())
        text.append("")
    text.extend(["## Methods", ""])
    for method in ("__constructor", *ORDER):
        fn = functions[method]
        args = ", ".join(i["name"] + ": " + i["type"] for i in fn["inputs"])
        result = ", ".join(fn["outputs"]) or "void"
        text.extend([f"### \u0060{method}({args}) → {result}\u0060", "", fn["doc"], ""])
    text.extend(["## Events", ""])
    for key, val in sorted(events.items()):
        text.extend([f"### {key}", "", val["doc"].replace("\\n", "\n"), ""])
    text.extend(["## Contract errors", ""])
    for item in errors["cases"]:
        text.append(f"- **{item['value']} {item['name']}**  " + item["doc"].replace("\\n", " "))
    (directory / "interface.md").write_text("\n".join(text) + "\n", encoding="utf-8")
    print("Matched all 17 spec entries, including 11 method, 5 event and 15 error descriptions")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build", choices=("cpu", "memory"), help="Check local build and proof files")
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    if args.build:
        check_build(args.directory, args.build)
    else:
        inspect(args.directory)
