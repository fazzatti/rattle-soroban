"""Symbolic execution for the supported, loop-free Wasm and ledger operations."""
from dataclasses import dataclass, replace

import z3 as z
from wasm import require


def pack(n):
    return z.Concat(n, z.BitVecVal(4, 32))


def canonical(word):
    return z.Extract(31, 0, word) == 4


def boolean(condition):
    return z.If(condition, z.BitVecVal(1, 32), z.BitVecVal(0, 32))


@dataclass(frozen=True)
class Slot:
    present: z.BoolRef
    raw: z.BitVecRef


@dataclass
class State:
    stack: list
    locals: list
    path: z.BoolRef
    slots: dict
    accesses_ok: z.BoolRef
    invalid_read: z.BoolRef
    writes: tuple = ()
    trapped: bool = False

    def branch(self, guard):
        return replace(self, stack=self.stack.copy(), locals=self.locals.copy(),
                       slots=self.slots.copy(), path=z.And(self.path, guard))

    def ledger(self, name):
        kind = self.stack.pop()
        if name == "_":
            new = self.stack.pop()
        key = z.simplify(self.stack.pop())
        require(z.is_bv_value(key), "dynamic storage key")
        key = key.as_long()
        # Continue a forbidden access with dummy data so the offending path
        # can still be reported. No feasible such path can pass verification.
        self.accesses_ok = z.And(self.accesses_ok, key in self.slots, kind == 2)
        current = self.slots.get(key, Slot(z.BoolVal(False), z.BitVecVal(0, 64)))
        if name == "0":  # has_contract_data -> Bool
            self.stack.append(z.If(current.present, z.BitVecVal(1, 64), z.BitVecVal(0, 64)))
        elif name == "1":  # get_contract_data -> Val
            self.accesses_ok = z.And(self.accesses_ok, current.present)
            self.invalid_read = z.Or(self.invalid_read, z.Not(canonical(current.raw)))
            self.stack.append(current.raw)
        elif name == "_":  # put_contract_data -> Void
            self.accesses_ok = z.And(self.accesses_ok, canonical(new))
            self.slots[key] = Slot(z.BoolVal(True), new)
            self.writes += (key,)
            self.stack.append(z.BitVecVal(2, 64))
        else:
            raise ValueError(f"unmodeled host function {name}")


COMPARE = {"eq": lambda a, b: a == b, "ne": lambda a, b: a != b,
           "lt_u": z.ULT, "gt_u": z.UGT, "le_u": z.ULE, "ge_u": z.UGE}
BINARY = {"add": lambda a, b: a + b, "or": lambda a, b: a | b, "and": lambda a, b: a & b,
          "shl": lambda a, b: a << (b & 63), "shr_u": lambda a, b: z.LShR(a, b & 63)}


def execute(imports, ops, s):
    """Enumerate both arms of every if. The accepted subset has no loops."""
    stack = s.stack
    for index, (op, arg) in enumerate(ops):
        if op == "if":
            cond = stack.pop() != 0
            tail = ops[index + 1:]
            yield from execute(imports, arg[0] + tail, s.branch(cond))
            yield from execute(imports, arg[1] + tail, s.branch(z.Not(cond)))
            return
        if op == "unreachable":
            s.trapped = True
            yield s
            return
        if op == "call":
            require(arg < len(imports), "only calls to the modeled host are allowed")
            s.ledger(imports[arg])
        elif op == "const":
            stack.append(z.BitVecVal(*arg))
        elif op == "drop":
            stack.pop()
        elif op == "local.get":
            stack.append(s.locals[arg])
        elif op == "local.set":
            s.locals[arg] = stack.pop()
        elif op == "local.tee":
            s.locals[arg] = stack[-1]
        elif op == "i32.wrap_i64":
            stack.append(z.Extract(31, 0, stack.pop()))
        elif op.endswith(".eqz"):
            stack.append(boolean(stack.pop() == 0))
        elif op != "nop":
            kind = op.split(".")[1]
            b, a = stack.pop(), stack.pop()
            if kind in COMPARE:
                stack.append(boolean(COMPARE[kind](a, b)))
            else:
                stack.append(BINARY[kind](a, b))
    require(len(stack) == 1 and stack[0].size() == 64, "expected one i64 result")
    yield s


def paths_for(imports, function, arguments, slots):
    locals_ = list(arguments) + [z.BitVecVal(0, w) for w in function.locals]
    initial = State([], locals_, z.BoolVal(True), slots.copy(), z.BoolVal(True), z.BoolVal(False))
    paths = []
    for state in execute(imports, function.ops, initial):
        require(len(paths) < 4096, "exceeded 4096 symbolic paths")
        paths.append(state)
    return paths


def counterexample(paths, specification):
    # Check that every input takes some path, and no feasible path violates
    # the specification. Free variables range over every possible bit pattern.
    covered = z.Or(*[s.path for s in paths])
    violations = [z.And(s.path, z.Not(specification(s))) for s in paths]
    return z.Or(z.Not(covered), *violations)
