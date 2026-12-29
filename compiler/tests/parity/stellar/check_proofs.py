"""Bind every reviewed or generated Stellar proof to its source and guest."""

import hashlib
import json
import re
import sys
from pathlib import Path
from typing import NamedTuple

from annotate import annotate


HERE = Path(__file__).resolve().parent
ZIP = ("zip_base", "zip_test", "zip_exit", "zip_pull", "zip_step", "zip_items", "zip_reply")
INDUCTION = {
    "account": {
        "__constructor": ("base", "test", "exit", "membership", "count", "increments"),
        "__check_auth": ("empty_map",),
    },
    "alloc": {"sum": ("base", "test", "checked_additions", "step", "overflow", "exit")},
    "atomic_multiswap": {
        "multi_swap": (
            "base", "outer", "restart", "test", "progress",
            "guards", "selection", "continue", "consume", "order",
        ),
    },
    "groth16_verifier_contracts_bls12_381_verifier": {"verify_proof": ZIP},
    "groth16_verifier_contracts_bn254_verifier": {"verify_proof": ZIP},
    "merkle_distribution": {"claim": ("base", "test", "step", "exit", "frame")},
}

# In addition to checking the header, require the symbolic inputs used
# by each step so that relabelling an entry query cannot supply a step.
class CheckedItem(NamedTuple):
    ty: str
    vector: str
    index: str

    def occurs(self, body):
        # A contract argument carries raw Vals. The step must both test
        # and decode the selected element. Z3 can use the selection inline
        # or give it a fresh local name. Match both uses to that same term.
        item = f"(|item_Vec({self.ty})_Val| {self.vector} {self.index})"
        terms = [item, *re.findall(r"\(let \(\((\?x[0-9]+) " + re.escape(item) + r"\)\)", body)]
        for operation in ("accepts", "unbox"):
            symbol = f"{operation}_{self.ty}"
            if "(" in self.ty:
                symbol = f"|{symbol}|"
            if not any(f"({symbol} {term})" in body for term in terms):
                return False
        return True


MEMBERSHIP = (CheckedItem("BytesN(32)", "arg_signers", "arg_i"),)
INDEXED = {
    "account": {
        "__constructor.item": MEMBERSHIP,
        "__check_auth.item": (CheckedItem('Named("AccSignature")', "arg_signatures", "arg_i"),),
        "__check_auth.context": (
            CheckedItem('Named("Context")', "arg_auth_context", "arg_j"),
            "host_policy_previous_", "host_policy_key_",
        ),
    },
    "atomic_multiswap": {
        "multi_swap.item": (
            CheckedItem('Named("SwapSpec")', "arg_swaps_a", "arg_i"),
            CheckedItem('Named("SwapSpec")', "arg_swaps_b", "arg_j"),
        ),
    },
    "modular_account": {
        "__constructor.item": (
            CheckedItem('Address', "arg_signers", "arg_i"), "|has_persistent[Signer/1]|",
        ),
        "__check_auth.item": (
            "|item_Vec(Address)_Address| "
            "|host_get_delegated_signers_for_current_auth_check_Vec(Address)_[]| arg_i",
            "|has_persistent[Signer/1]|",
        ),
    },
    "multisig_1_of_n_account_contract": {"__constructor.item": MEMBERSHIP},
}


def require(test, message):
    if not test:
        raise ValueError(message)


def query(file, label, digest):
    body = file.read_text()
    header = f"; {label} counterexample, wasm sha256 {digest}\n"
    require(body.startswith(header), f"{file}: wrong entry or module")
    require(
        "(assert" in body and body.rstrip().endswith("(check-sat)")
        and body.count("(check-sat)") == 1,
        f"{file}: incomplete query",
    )
    return body


def check_member(root, member, methods, review):
    name = member.replace("-", "_")
    source = (root / "source" / f"reference-{member}.rt").read_text()
    if review.is_file():
        source = annotate(source, review.read_text())
        require(
            (root / "reviewed" / f"{name}.rt").read_text() == source,
            f"{member}: review differs from the checked-in rules",
        )
    require("// TODO: specify " not in source, f"{member}: missing rules")
    proofs = root / "proofs" / name
    spec = json.loads((proofs / "spec.json").read_text())
    require(
        len(spec) == 1 and spec[0].get("typed") == source,
        f"{member}: replay spec does not contain the verified source",
    )
    require((proofs / "model.rt").read_text().strip(), f"{member}: no model")
    module = root / "rattle" / f"{name}.wasm"
    digest = hashlib.sha256(module.read_bytes()).hexdigest()
    expected = {proofs / f"{method}.smt2": method for method in methods}
    require(methods and len(expected) == len(methods), f"{member}: missing or repeated entry")
    for method, kinds in INDUCTION.get(name, {}).items():
        require(method in methods, f"{member}: missing inductive entry {method}")
        for kind in kinds:
            expected[proofs / "induction" / method / f"{kind}.smt2"] = f"{method} induction {kind}"
    indexed = INDEXED.get(name, {})
    for step in indexed:
        method = step.split(".")[0]
        require(method in methods, f"{member}: missing indexed entry {method}")
        expected[proofs / f"{step}.smt2"] = step
    observed = set(proofs.rglob("*.smt2"))
    require(observed == expected.keys(), f"{member}: unexpected proof set {observed ^ expected.keys()}")
    for file, label in expected.items():
        body = query(file, label, digest)
        # Ignore declarations and comments. Delegated signers already
        # have a typed host source, unlike caller-supplied vectors.
        assertions = re.sub(r";[^\n]*", "", body[body.index("(assert"):])
        for marker in indexed.get(file.stem, ()):
            found = marker.occurs(assertions) if isinstance(marker, CheckedItem) else marker in assertions
            require(found, f"{member}/{file.stem}: missing indexed input {marker}")
    return [f"{name}\t{method}\t{digest}" for method in methods]


def check(root, fixtures=HERE):
    members = (root / "contracts").read_text().splitlines()
    contracts = set(members)
    require(contracts and len(contracts) == len(members), "missing or repeated contract")
    ports = (fixtures / "verified.txt").read_text().splitlines()
    rows = []
    seen = set()
    reviewed = {p.stem for p in (fixtures / "rules").glob("*.rules")}
    for port in ports:
        member, *methods = port.split()
        name = member.replace("-", "_")
        require(member in contracts and name not in seen, f"unexpected port: {member}")
        seen.add(name)
        rows.extend(check_member(root, member, methods, fixtures / "rules" / f"{name}.rules"))
    require(seen == {m.replace("-", "_") for m in contracts}, "every contract must have a proof")
    require(reviewed <= seen, f"unused rules: {reviewed - seen}")
    require({p.stem for p in (root / "reviewed").glob("*.rt")} == reviewed, "review set changed")
    require({p.name for p in (root / "proofs").iterdir()} == seen, "proof set changed")
    return rows


if __name__ == "__main__":
    for row in check(Path(sys.argv[1])):
        print(row)
