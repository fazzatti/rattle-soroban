"""Executable checks for the direct SDK impls in operations.py.

Use a single Val input and a singleton Vec output. Binary operands travel
as a two-element SDK Vec so the host can vary each input independently.
All SDK service calls, including the arithmetic wrappers, are opaque.
"""

import re

import operations

HEADER = """use soroban_sdk::{
    address_payload::AddressPayload, iter::UnwrappedEnumerable,
    prng::{Fill, Gen, GenLen, Shuffle}, ConversionError, InvokeError,
};
"""

ITERATOR = "UnwrappedIter<I, T, E>"
SERVICES = {
    "Env": "e",
    "events::Events": "e.events()",
    "ledger::Ledger": "e.ledger()",
    "logs::Logs": "e.logs()",
    "storage::Storage": "e.storage()",
}
OPERATORS = {"Add": "+", "Sub": "-", "Mul": "*"}


def method_name(index, trait):
    snake = re.sub(r"(?<!^)([A-Z])", r"_\1", trait).lower()
    return f"{snake}_{index:03}"


def sample_type(owner):
    owner = owner.removeprefix("&").removeprefix("auth::")
    return {
        "AddressPayload": "Address",
        "InvokeError": "Error",
        "Hash<32>": "Bytes",
    }.get(owner, owner)


def inputs(trait, owner, rhs):
    """Return sample names understood by the paired host's valid() helper."""
    if owner in SERVICES or trait in ("Default", "Gen", "GenLen"):
        return "u32", "-"
    if owner == ITERATOR:
        return ("u32" if trait == "Clone" else "Vec<u32>"), "-"
    other = sample_type(rhs) if trait in operations.BINARY else "-"
    return sample_type(owner), other


def decode(lines, ty, name, value):
    """Only the concrete SDK inputs come from the host, never service handles."""
    ty = ty.removeprefix("&").removeprefix("auth::")
    if ty == "Val":
        lines.append(f"let {name} = {value};")
        return
    sample = sample_type(ty)
    if ty in ("ConversionError", "InvokeError"):
        sample = "Error"
    target = name if sample == ty else name + "_input"
    lines.append(f"let {target}: {sample} = FromVal::from_val(&e, &{value});")
    if ty == "AddressPayload":
        lines.append(f"let {name} = {target}.to_payload().unwrap();")
    elif ty == "Hash<32>":
        lines.append(f"let {name} = e.crypto().sha256(&{target});")
    elif ty in ("ConversionError", "InvokeError"):
        lines.append(f"let {name} = {ty}::from({target});")


def clone(lines, owner):
    if owner in SERVICES:
        lines.append(f"let copied = {SERVICES[owner]}.clone();")
        if owner == "events::Events":
            lines.append("copied.publish((37u32,), raw);")
            return "raw"
        if owner == "logs::Logs":
            # The logger itself is disabled in release. Its arguments
            # must still run once, even when no diagnostic is emitted.
            lines.extend([
                "let mut seen: u32 = FromVal::from_val(&e, &raw);",
                'copied.log("seen {}", &[{ seen = seen.wrapping_add(1); seen }.into_val(&e)]);',
            ])
            return "seen.into_val(&e)"
        method = {
            "Env": "ledger().sequence()",
            "ledger::Ledger": "sequence()",
            "storage::Storage": "max_ttl()",
        }[owner]
        return f"copied.{method}.into_val(&e)"
    if owner == ITERATOR:
        lines.extend([
            "let n: u32 = FromVal::from_val(&e, &raw);",
            "let values = [n, n.wrapping_add(1), n.wrapping_add(2)];",
            "let mut it = values.into_iter().map(|x| Ok::<u32, u32>(x)).unwrapped();",
            "let first = it.next();",
            "let mut copy = it.clone();",
            "let next = it.next();",
            "let same = copy.next();",
        ])
        return "(first, next, same, copy.len() as u32, it.len() as u32).into_val(&e)"
    decode(lines, owner, "item", "raw")
    lines.append("let copied = item.clone();")
    if owner == "InvokeError":
        return """match copied {
            InvokeError::Contract(n) => Val::from(n),
            InvokeError::Abort => Val::VOID.to_val(),
        }"""
    if owner == "AddressPayload":
        return "copied.to_address(&e).into_val(&e)"
    if owner == "Hash<32>":
        return "copied.to_bytes().into_val(&e)"
    if owner == "Val":
        return "copied"
    return "copied.into_val(&e)"


def binary(lines, trait, owner, rhs):
    if rhs == "-":
        raise ValueError(f"missing right operand for {trait}")
    lines.append("let pair: Vec<Val> = FromVal::from_val(&e, &raw);")
    decode(lines, owner, "a", "pair.get_unchecked(0)")
    decode(lines, rhs, "b", "pair.get_unchecked(1)")
    if trait in OPERATORS:
        return f"(a {OPERATORS[trait]} b).into_val(&e)"
    if trait == "PartialEq":
        return "(a == b, a != b).into_val(&e)"
    if trait == "PartialOrd":
        lines.append("let order = a.partial_cmp(&b).unwrap();")
        return "(order.is_lt(), order.is_eq(), a < b, a <= b, a > b, a >= b).into_val(&e)"
    # The equality case is observable. Ord::min keeps the first value,
    # Ord::max the second, and clamp keeps self when already in range.
    lines.extend([
        "let order = a.cmp(&b);",
        "let first = a.to_val();",
        "let second = b.to_val();",
        "let lo = a.clone().min(b.clone());",
        "let hi = a.clone().max(b);",
        "let limited = a.clamp(lo.clone(), hi.clone());",
        "let left = first.shallow_eq(&lo.to_val());",
        "let right = second.shallow_eq(&hi.to_val());",
        "let kept = first.shallow_eq(&limited.to_val());",
    ])
    return "(order.is_lt(), order.is_eq(), lo, hi, limited, left, right, kept).into_val(&e)"


def iteration(lines, trait, owner):
    if trait == "IntoIterator":
        decode(lines, owner, "item", "raw")
        base = "(&item)" if owner.startswith("&") else "item"
        lines.append(f"let mut it = {base}.into_iter();")
        project = ".map(|v| v as u32)" if owner.startswith("Bytes") else ""
        lines.extend([
            "let before = it.len() as u32;",
            f"let first = it.next(){project};",
            f"let second = it.next(){project};",
        ])
        return "(before, first, second, it.len() as u32).into_val(&e)"
    lines.append("let items: Vec<u32> = FromVal::from_val(&e, &raw);")
    if trait == "Extend":
        lines.extend(["let mut out = items;", "Extend::extend(&mut out, [37u32, 91u32]);"])
        return "out.into_val(&e)"
    lines.append("let mut it = items.try_iter().unwrapped();")
    if trait == "DoubleEndedIterator":
        lines.extend(["let front = it.next();", "let back = it.next_back();"])
        return "(front, back, it.len() as u32).into_val(&e)"
    if trait == "ExactSizeIterator":
        lines.extend(["let before = it.len() as u32;", "let first = it.next();"])
        return "(before, first, it.len() as u32).into_val(&e)"
    lines.extend(["let first = it.next();", "let (low, high) = it.size_hint();"])
    return "(first, low as u32, high.map(|n| n as u32)).into_val(&e)"


def random_operation(lines, trait, owner):
    # Use the guest's documented reseeding API in both comparison runs.
    lines.extend(["let rng = e.prng();", "rng.seed(Bytes::from_array(&e, &[37u8; 32]));"])
    if trait == "Gen":
        lines.append("let out = BytesN::<4>::gen(&rng);")
    elif trait == "GenLen":
        lines.extend([
            "let n: u32 = FromVal::from_val(&e, &raw);",
            "let out: Bytes = GenLen::gen_len(&rng, (n & 15) + 1);",
        ])
    else:
        decode(lines, owner, "item", "raw")
        lines.extend(["let mut out = item;", f"{trait}::{trait.lower()}(&mut out, &rng);"])
    return "out.into_val(&e)"


def guest_method(name, trait, owner, rhs):
    lines = []
    if trait in operations.BINARY:
        encoded = binary(lines, trait, owner, rhs)
    elif trait == "Neg":
        decode(lines, owner, "item", "raw")
        encoded = "(-&item).into_val(&e)" if owner.startswith("&") else "(-item).into_val(&e)"
    elif trait == "Clone":
        encoded = clone(lines, owner)
    elif trait == "Default" and owner in ("Env", "Val"):
        encoded = "Val::default()" if owner == "Val" else "Env::default().ledger().sequence().into_val(&e)"
    elif trait in ("IntoIterator", "Iterator", "DoubleEndedIterator", "ExactSizeIterator", "Extend"):
        encoded = iteration(lines, trait, owner)
    elif trait in ("Fill", "Gen", "GenLen", "Shuffle"):
        encoded = random_operation(lines, trait, owner)
    else:
        raise ValueError(f"unexpected guest operation: {trait} {owner} {rhs}")
    lines.append(f"Vec::<Val>::from_array(&e, [{encoded}])")
    body = "\n        ".join(lines)
    parameter = "raw" if re.search(r"\braw\b", body) else "_raw"
    return f"""    pub fn {name}(e: Env, {parameter}: Val) -> Vec<Val> {{
        {body}
    }}
"""
