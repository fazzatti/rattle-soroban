"""Strict decoder for a specified set of u32 exports. No compiler code is shared.

Validate the same bytes first (including Wasm typing, lengths and LEB128
bounds), then accept only the instruction set with semantics in machine.py.
"""
from dataclasses import dataclass
from io import BytesIO
from struct import pack
import subprocess


def require(ok, message):
    if not ok:
        raise ValueError(message)


class Reader(BytesIO):
    def take(self, size):
        value = self.read(size)
        require(len(value) == size, "truncated module")
        return value

    def byte(self):
        return self.take(1)[0]

    def leb(self, signed=False):
        n = 0
        for shift in range(0, 70, 7):
            b = self.byte()
            n |= (b & 127) << shift
            if b < 128:
                return n - (1 << (shift + 7)) if signed and b & 64 else n
        raise ValueError("overlong LEB128")

    def blob(self):
        return self.take(self.leb())

    def name(self):
        return self.blob().decode("utf-8")

    def done(self):
        require(not self.read(1), "unexpected trailing bytes")


# WebAssembly binary opcodes, MVP integer subset. Reject unknown instructions
# even in branches the checker later determines to be infeasible.
SIMPLE = {
    0x00: "unreachable", 0x01: "nop", 0x1A: "drop",
    0x45: "i32.eqz", 0x46: "i32.eq", 0x47: "i32.ne",
    0x50: "i64.eqz", 0x51: "i64.eq", 0x52: "i64.ne",
    0x54: "i64.lt_u", 0x56: "i64.gt_u", 0x58: "i64.le_u", 0x5A: "i64.ge_u",
    0x7C: "i64.add", 0x83: "i64.and", 0x84: "i64.or",
    0x86: "i64.shl", 0x88: "i64.shr_u", 0xA7: "i32.wrap_i64",
}
INDEXED = {0x10: "call", 0x20: "local.get", 0x21: "local.set", 0x22: "local.tee"}


def block(r, allow_else=False):
    ops = []
    while True:
        code = r.byte()
        if code == 0x0B or (code == 0x05 and allow_else):
            return ops, code == 0x05
        if code in SIMPLE:
            ops.append((SIMPLE[code], None))
        elif code in INDEXED:
            ops.append((INDEXED[code], r.leb()))
        elif code in (0x41, 0x42):
            ops.append(("const", (r.leb(signed=True), 32 if code == 0x41 else 64)))
        elif code == 0x04:
            require(r.byte() in (0x40, 0x7E, 0x7F), "unsupported if signature")
            yes, has_else = block(r, allow_else=True)
            no = block(r)[0] if has_else else []
            ops.append(("if", (yes, no)))
        else:
            raise ValueError(f"unsupported opcode 0x{code:02x}")


@dataclass
class Function:
    locals: list
    ops: list


def function(raw):
    r = Reader(raw)
    widths = []
    for _ in range(r.leb()):
        count, kind = r.leb(), r.byte()
        require(kind in (0x7E, 0x7F) and count < 1024, "unsupported local type or size")
        widths += [64 if kind == 0x7E else 32] * count
    ops, _ = block(r)
    r.done()
    return Function(widths, ops)


def xdr_name(name):
    raw = name.encode("ascii")
    return pack(">I", len(raw)) + raw + bytes(-len(raw) % 4)


def interface(name, args):
    # FunctionV0, empty docs, XDR names, u32 inputs and one u32 result.
    inputs = b"".join(pack(">I", 0) + xdr_name(arg) + pack(">I", 4) for arg in args)
    return (pack(">II", 0, 0) + xdr_name(name) + pack(">I", len(args))
            + inputs + pack(">II", 1, 4))


def decode(wasm, signatures):
    subprocess.run(["wasm-tools", "validate"], input=wasm, check=True)
    r = Reader(wasm)
    require(r.take(8) == b"\0asm\1\0\0\0", "expected a core WebAssembly module")
    sections, custom = {}, {}
    while r.tell() < len(wasm):
        kind, payload = r.byte(), Reader(r.blob())
        if kind == 0:
            name = payload.name()
            require(name not in custom, f"duplicate {name}")
            custom[name] = payload.read()
        else:
            # No start, tables, elements, data, tags or other entry paths.
            require(kind in (1, 2, 3, 5, 6, 7, 10) and kind not in sections,
                    f"unsupported or duplicate section {kind}")
            sections[kind] = payload

    require(custom.get("contractenvmetav0") == pack(">III", 0, 26, 0), "wrong host interface")
    expected = b"".join(interface(name, args) for name, args in signatures.items())
    require(signatures and custom.get("contractspecv0") == expected,
            "unexpected Soroban interface")
    types = []
    s = sections[1]
    for _ in range(s.leb()):
        require(s.byte() == 0x60, "expected function type")
        args, results = s.blob(), s.blob()
        require(all(t == 0x7E for t in args) and results == b"\x7e", "unsupported signature")
        types.append(len(args))
    s.done()

    s = sections.get(2, Reader(b"\x00"))
    imports = []
    for _ in range(s.leb()):
        module, name = s.name(), s.name()
        require(module == "l" and name in ("0", "1", "_") and s.byte() == 0,
                f"unexpected import {module}.{name}")
        require(types[s.leb()] == (3 if name == "_" else 2), "wrong ledger call type")
        imports.append(name)
    s.done()
    require(len(set(imports)) == len(imports), "duplicate host imports")
    s = sections[3]
    arities = [types[s.leb()] for _ in range(s.leb())]
    s.done()

    # Memory and defined globals cannot affect execution: no accepted opcodes
    # access either. Validate the module as a whole before making this reduction.
    s = sections[7]
    exports = {}
    for _ in range(s.leb()):
        name, kind, index = s.name(), s.byte(), s.leb()
        if kind == 0:
            exports[name] = index - len(imports)
        else:
            require(kind in (2, 3), f"unexpected export {name}")
    s.done()
    require(exports.keys() == signatures.keys(), "unexpected Wasm exports")
    require(set(exports.values()) == set(range(len(arities))), "expected defined entry points only")
    for name, index in exports.items():
        require(arities[index] == len(signatures[name]), f"{name}: wrong entry point type")
    s = sections[10]
    require(s.leb() == len(arities), "wrong function count")
    functions = [function(s.blob()) for _ in arities]
    s.done()
    return imports, {k: functions[v] for k, v in exports.items()}
