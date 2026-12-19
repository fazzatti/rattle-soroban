#!/usr/bin/env python3
"""Prove the counter specification on a concrete, optimized Wasm module."""
import argparse
from hashlib import sha256
from pathlib import Path
import sys

import z3 as z

# Reuse the compiler's bytecode decoder and symbolic executor. Only these
# proof obligations belong to the deployed example.
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "src/verifier"))
from machine import Slot, counterexample, pack, paths_for
from wasm import decode, require


# Independent input model. Quantification is by UNSAT of a counterexample
# query over free variables. Absent slots leave the old bits unconstrained.
PRESENT = z.Bool("present")
RAW = z.BitVec("stored", 64)
COUNT = 175350020366  # Soroban Symbol("count") encoded as a small symbol
MAX = (1 << 32) - 1
MALFORMED = z.And(PRESENT, z.Extract(31, 0, RAW) != 4)
OLD = z.If(PRESENT, z.Extract(63, 32, RAW), z.BitVecVal(0, 32))


def specification(name, s):
    """A state transition specified independently of code generation."""
    must_fail = MALFORMED if name == "get" else z.Or(MALFORMED, OLD == MAX)
    if s.trapped:
        return z.And(s.accesses_ok, must_fail, not s.writes)
    if name == "get":
        return z.And(s.accesses_ok, z.Not(must_fail), not s.writes,
                     s.stack[0] == pack(OLD))
    # Nonoverflow is an obligation, not a precondition. The successful sum
    # must also be strictly larger under unsigned order.
    after = OLD + 1
    return z.And(s.accesses_ok, z.Not(must_fail), z.UGT(after, OLD),
                 s.writes == (COUNT,), s.slots[COUNT].present,
                 s.slots[COUNT].raw == pack(after), s.stack[0] == s.slots[COUNT].raw)


def prove(wasm, save=None):
    imports, functions = decode(wasm, {"get": [], "increment": []})
    digest = sha256(wasm).hexdigest()
    print(f"SHA-256 {digest} ({len(wasm)} bytes), Z3 {z.get_version_string()}")
    queries = {}
    for name, function in functions.items():
        paths = paths_for(imports, function, [], {COUNT: Slot(PRESENT, RAW)})
        solver = z.SolverFor("QF_BV")
        solver.set(timeout=30000)
        solver.add(counterexample(paths, lambda s: specification(name, s)))
        result = solver.check()
        if result == z.sat:
            model = solver.model()
            exists = model.eval(PRESENT, model_completion=True)
            raw = model.eval(RAW, model_completion=True).as_long()
            description = "absent" if z.is_false(exists) else f"raw=0x{raw:016x}"
            raise ValueError(f"{name}: counterexample ({description})")
        require(result == z.unsat, f"{name}: solver returned {result}")
        print(f"{name}: UNSAT, no counterexample across {len(paths)} symbolic paths")
        queries[name] = (f"; {name} counterexample, sha256 {digest}\n"
                         f"(set-logic QF_BV)\n{solver.sexpr()}\n(check-sat)\n")
    if save:
        save.mkdir(parents=True, exist_ok=True)
        for name, query in queries.items():
            (save / f"{name}.smt2").write_text(query)
    print("PASS: default zero, read purity, checked increment, return/state agreement, "
          "write isolation, no write on overflow or invalid type")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wasm", type=Path)
    parser.add_argument("--smt-dir", type=Path, help="export SMT-LIB queries after both proofs pass")
    args = parser.parse_args()
    try:
        prove(args.wasm.read_bytes(), args.smt_dir)
    except (ValueError, KeyError, IndexError, OSError) as error:
        sys.exit(f"REJECT: {error}")
