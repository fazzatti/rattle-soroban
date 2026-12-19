#!/usr/bin/env python3
"""Check inline u32 contracts against a specific optimized Wasm binary."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import sys

import z3 as z

# The CLI runs this file in Python isolated mode from a private build directory.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from machine import Slot, canonical, counterexample, paths_for
from wasm import decode, require


ALPHABET = "_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
COMPARE = {"==": lambda x, y: x == y, "!=": lambda x, y: x != y,
           "<=": z.ULE, ">=": z.UGE, "<": z.ULT, ">": z.UGT}


def symbol(name):
    """Encode a Soroban small symbol independently of the emitter."""
    require(1 <= len(name) <= 9, "invalid small symbol length")
    bits = 0
    for char in name:
        bits = bits * 64 + ALPHABET.index(char) + 1
    return bits * 256 + 14


def unsigned(word):
    return z.ZeroExt(32, z.Extract(63, 32, word))


def prior(slot):
    return z.If(slot.present, unsigned(slot.raw), z.BitVecVal(0, 64))


def solver_for(formula):
    solver = z.SolverFor("QF_BV")
    solver.set(timeout=30000)
    solver.add(formula)
    return solver


def render(clause):
    def expression(terms):
        def text(term):
            kind, value = next(iter(term.items()))
            return f"old({value})" if kind == "old" else str(value)
        return " + ".join(map(text, terms))
    lhs, rhs = expression(clause["left"]), expression(clause["right"])
    return f"line {clause['line']}: {clause['kind']} {{ {lhs} {clause['op']} {rhs} }}"


class Contract:
    def __init__(self, entry):
        self.name = entry["name"]
        self.clauses = entry["clauses"]
        args, keys = entry["args"], entry["keys"]
        require(re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]{0,31}", self.name),
                "invalid export name")
        require(len(args) <= 32 and len(set(args + keys)) == len(args + keys)
                and not set(args + keys) & {"old", "result"}, "ambiguous names")
        require(all(re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]{0,29}", arg) for arg in args),
                "invalid argument name")
        self.args = {arg: z.BitVec(f"arg_{arg}", 64) for arg in args}
        self.keys = {key: symbol(key) for key in keys}
        self.before = {code: Slot(z.Bool(f"present_{key}"), z.BitVec(f"raw_{key}", 64))
                       for key, code in self.keys.items()}
        self.valid_args = z.And(*[canonical(word) for word in self.args.values()])
        self.valid_slots = z.And(*[z.Implies(slot.present, canonical(slot.raw))
                                   for slot in self.before.values()])
        self.writable = set()
        self.ensures = []
        requires, traps = [], []
        for clause in self.clauses:
            kind = clause["kind"]
            require(kind in ("requires", "traps_if", "ensures"), "unsupported clause")
            require(clause["op"] in COMPARE and type(clause["line"]) is int, "bad comparison")
            for terms in (clause["left"], clause["right"]):
                # At most 2^32 u32 summands fit exactly into 64 unsigned bits.
                require(0 < len(terms) <= 1 << 32, "bad specification sum")
                for term in terms:
                    self.check_term(term, kind == "ensures")
            if kind == "ensures":
                self.ensures.append(clause)
            elif kind == "requires":
                requires.append(self.eval_clause(clause))
            else:
                traps.append(self.eval_clause(clause))
        require(self.ensures, f"{self.name}: missing ensures clause")
        self.pre = z.And(*requires)
        self.traps = z.Or(*traps)
        self.has_traps = bool(traps)
        # A contradictory domain cannot certify a function vacuously.
        valid = z.And(self.valid_args, self.valid_slots)
        for label, expr in [("requires", self.pre)] + [("traps_if", e) for e in traps]:
            status = solver_for(z.And(valid, expr)).check()
            require(status != z.unknown, f"{self.name}: solver returned unknown for {label}")
            require(status == z.sat, f"{self.name}: unsatisfiable {label}")

    def check_term(self, term, post):
        require(len(term) == 1, "expected one term")
        kind, value = next(iter(term.items()))
        if kind == "literal":
            require(type(value) is int and 0 <= value < 1 << 32, "bad u32 constant")
        elif kind == "old":
            require(post and value in self.keys, "old() requires an ensures storage key")
        elif kind == "name":
            require(value in self.args or value in self.keys or (post and value == "result"),
                    f"unknown specification name {value}")
            if post and value in self.keys:
                self.writable.add(self.keys[value])
        else:
            raise ValueError(f"unknown specification term {kind}")

    def eval_clause(self, clause, state=None):
        def term_value(term):
            if "literal" in term:
                return z.BitVecVal(term["literal"], 64)
            if "old" in term:
                return prior(self.before[self.keys[term["old"]]])
            name = term["name"]
            if name == "result":
                return unsigned(state.stack[0])
            if name in self.args:
                return unsigned(self.args[name])
            key = self.keys[name]
            if state is None:
                return prior(self.before[key])
            return unsigned(state.slots[key].raw)

        def total(side):
            return sum(map(term_value, clause[side]), z.BitVecVal(0, 64))
        return COMPARE[clause["op"]](total("left"), total("right"))

    def obligations(self, state):
        # Safety checks apply even outside the declared success domain.
        yield "invalid ledger access or value", state.accesses_ok
        yield "write outside the specified storage keys", set(state.writes) <= self.writable
        if state.trapped:
            yield "write before trap", not state.writes
        else:
            yield "accepted malformed argument", self.valid_args
            yield "accepted malformed storage read", z.Not(state.invalid_read)
            yield "malformed returned u32", canonical(state.stack[0])

        valid = z.And(self.valid_args, self.valid_slots)
        if self.has_traps:
            yield "requires and traps_if overlap or leave a gap", z.Implies(
                valid, z.Xor(self.pre, self.traps))
        succeeds = z.And(valid, self.pre)
        if state.trapped:
            yield "unexpected trap under requires", z.Not(succeeds)
        else:
            for clause in self.clauses:
                if clause["kind"] == "traps_if":
                    yield "expected a trap under " + render(clause), z.Not(
                        z.And(valid, self.eval_clause(clause)))
            for name, code in self.keys.items():
                if code in self.writable:
                    slot = state.slots[code]
                    yield f"missing or invalid final '{name}'", z.Implies(
                        succeeds, z.And(slot.present, canonical(slot.raw)))
            for clause in self.ensures:
                yield render(clause), z.Implies(succeeds, self.eval_clause(clause, state))

    def simple_model(self, solver):
        """Prefer small, replayable examples after SAT. Never restrict the proof."""
        original = solver.model()
        solver.set(timeout=300)
        empty = z.And(*[z.Not(slot.present) for slot in self.before.values()])
        for bound in (0, 1, 4):
            small = [z.ULE(unsigned(word), bound) for word in self.args.values()]
            small.extend(z.ULE(prior(slot), bound) for slot in self.before.values())
            for storage in (empty, self.valid_slots):
                if solver.check(self.valid_args, storage, *small) == z.sat:
                    return solver.model()
        return original

    def witness(self, model, paths):
        def yes(expr):
            if isinstance(expr, bool):
                return expr
            return z.is_true(model.eval(expr, model_completion=True))

        def show(word):
            value = model.eval(word, model_completion=True).as_long()
            return str(value >> 32) if value & 0xffffffff == 4 else f"raw=0x{value:016x}"

        def storage(slots):
            items = []
            for name, key in self.keys.items():
                slot = slots[key]
                value = show(slot.raw) if yes(slot.present) else "absent"
                items.append(f"{name}={value}")
            return "{" + ", ".join(items) + "}"

        args = ", ".join(f"{name}={show(arg)}" for name, arg in self.args.items())
        details = f"{self.name}: counterexample ({args}), before {storage(self.before)}"
        for state in paths:
            if yes(state.path):
                failed = [label for label, expr in self.obligations(state) if not yes(expr)]
                if failed:
                    outcome = "trap" if state.trapped else f"result={show(state.stack[0])}"
                    return (f"{details}, {outcome}, after {storage(state.slots)}, "
                            f"writes={len(state.writes)}\n  " + "\n  ".join(failed))
        return f"{details}: uncovered execution"

    def prove(self, imports, function, digest):
        paths = paths_for(imports, function, self.args.values(), self.before)

        def specification(state):
            return z.And(*[expr for _, expr in self.obligations(state)])

        solver = solver_for(counterexample(paths, specification))
        query = (f"; {self.name} counterexample, wasm sha256 {digest}\n"
                 f"(set-logic QF_BV)\n{solver.sexpr()}\n(check-sat)\n")
        result = solver.check()
        if result == z.sat:
            raise ValueError(self.witness(self.simple_model(solver), paths))
        require(result == z.unsat, f"{self.name}: solver returned {result}")
        scope = "all typed inputs" if self.has_traps or z.is_true(z.simplify(self.pre)) \
            else "success required only under requires"
        print(f"{self.name}: UNSAT, {len(paths)} paths, {len(self.ensures)} ensures, {scope}")
        return query


def prove(wasm, entries, save=None):
    signatures = {e["name"]: e["args"] for e in entries}
    require(len(signatures) == len(entries), "duplicate export")
    imports, functions = decode(wasm, signatures)
    digest = sha256(wasm).hexdigest()
    print(f"SHA-256 {digest} ({len(wasm)} bytes), Z3 {z.get_version_string()}")
    queries = {}
    for entry in entries:
        contract = Contract(entry)
        queries[contract.name] = contract.prove(imports, functions[contract.name], digest)
    if save:
        save.mkdir(parents=True, exist_ok=True)
        for name, query in queries.items():
            (save / f"{name}.smt2").write_text(query, encoding="utf-8")
        (save / "spec.json").write_text(json.dumps(entries, indent=2) + "\n", encoding="utf-8")
    print("PASS: all exported functions verified")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("spec", type=Path)
    parser.add_argument("wasm", help="optimized module path, or - for stdin")
    parser.add_argument("--smt-dir", type=Path)
    args = parser.parse_args()
    try:
        wasm = sys.stdin.buffer.read() if args.wasm == "-" else Path(args.wasm).read_bytes()
        prove(wasm, json.loads(args.spec.read_text(encoding="utf-8")), args.smt_dir)
    except (ValueError, KeyError, IndexError, TypeError, OSError, subprocess.CalledProcessError,
            z.Z3Exception, RecursionError) as error:
        sys.exit(f"REJECT: {error}")
