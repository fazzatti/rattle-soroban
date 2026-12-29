"""Pin the direct impls left after the SDK conversion inventories.

Only the trait-implementations section of public Wasm-target type pages is
in scope. Generic blanket impls, auto traits and the core trait's provided
methods are not separate implementations. An implementation shared between
the operand and result pages contributes one heading with both origins.
"""

import hashlib
import html
import posixpath
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

import traits


ARITHMETIC = {"Add", "Sub", "Mul", "Neg"}
COMPARISON = {"Ord", "PartialOrd", "PartialEq"}
BINARY = (ARITHMETIC - {"Neg"}) | COMPARISON
MARKERS = {"Eq", "Copy", "StructuralPartialEq", "FusedIterator", "ConstructorArgs", "Topics"}
EXCLUDED = {name: "marker" for name in MARKERS}
EXCLUDED.update(Debug="Rust formatter", CheckedEnvArg="raw environment")
COUNTS = {
    "Add": 5, "Sub": 2, "Mul": 5, "Neg": 12,
    "PartialEq": 27, "PartialOrd": 14, "Ord": 12,
    "Clone": 40, "Default": 2,
    "IntoIterator": 5, "Extend": 1, "Iterator": 1,
    "DoubleEndedIterator": 1, "ExactSizeIterator": 1,
    "Fill": 2, "Gen": 1, "GenLen": 1, "Shuffle": 1,
}
# Includes excluded signatures, reference depth, bounds, substitutions and
# all pages on which each declaration was seen, not just the overall count.
EXPECTED = "3c9e3b8fb8851429e3fbb2827b52749423385acdc227f7c91c430a75aae0204d"
TRAIT_PATH = {
    **{t: "core::ops::arith::" + t for t in ARITHMETIC},
    **{t: "core::cmp::" + t for t in COMPARISON | {"Eq"}},
    **{t: "soroban_sdk::prng::" + t for t in ("Gen", "GenLen", "Fill", "Shuffle")},
    "Copy": "core::marker::Copy",
    "StructuralPartialEq": "core::marker::StructuralPartialEq",
    "Clone": "core::clone::Clone",
    "Default": "core::default::Default",
    "Debug": "core::fmt::Debug",
    "Iterator": "core::iter::traits::iterator::Iterator",
    "DoubleEndedIterator": "core::iter::traits::double_ended::DoubleEndedIterator",
    "ExactSizeIterator": "core::iter::traits::exact_size::ExactSizeIterator",
    "FusedIterator": "core::iter::traits::marker::FusedIterator",
    "Extend": "core::iter::traits::collect::Extend",
    "IntoIterator": "core::iter::traits::collect::IntoIterator",
    "Topics": "soroban_sdk::events::Topics",
    "ConstructorArgs": "soroban_sdk::ConstructorArgs",
}


def linked(match, page):
    kind, href, title, name = match.groups()
    if kind == "trait":
        path = TRAIT_PATH.get(name) or traits.TRAIT_PATH.get(name)
        if path is None or title != "trait " + path:
            raise ValueError(f"unexpected trait on {page}: {title}")
        crate, *modules, leaf = path.split("::")
        target = "/".join(modules + [f"trait.{leaf}.html"])
        if crate == "core":
            target = traits.RUST + target
        else:
            href = posixpath.normpath(posixpath.join(posixpath.dirname(page), href))
        if href != target:
            raise ValueError(f"incorrect trait link on {page}: {href}")
        return path
    if kind == "associatedtype":
        # The Debug bounds on Vec and Map name TryFromVal::Error.
        resolved = posixpath.normpath(posixpath.join(posixpath.dirname(page), href))
        if (name, title, resolved) != (
            "Error", "type soroban_sdk::TryFromVal::Error", "trait.TryFromVal.html#associatedtype.Error"
        ):
            raise ValueError(f"unknown associated type on {page}: {title}")
        return name
    return traits.linked(match, page)


def declarations(page, document):
    section = document.partition('<h2 id="trait-implementations"')[2].partition('<h2 id=')[0]
    for block in section.split('<section id="impl-')[1:]:
        name = re.split(r'["%-]', block, maxsplit=1)[0]
        if name in traits.COUNTS or name == "TryFromVal":
            continue
        heading = re.match(r'[^"]+" class="impl">.*?<h3 class="code-header">(.*?)</h3>', block, re.S)
        if not heading or (name not in TRAIT_PATH and name != "CheckedEnvArg"):
            raise ValueError(f"review unexpected impl on {page}: {name}")
        header = heading[1]
        code = traits.LINK.sub(lambda m: linked(m, page), header)
        code = code.replace('<div class="where">', " ").replace("</div>", "")
        if "<" in code or ">" in code:
            raise ValueError(f"unresolved markup on {page}")
        signature = " ".join(html.unescape(code).split())
        path = TRAIT_PATH.get(name, name)
        head = signature.partition(" where ")[0]
        parsed = re.fullmatch(rf"impl(?:<[^>]+>)? {re.escape(path)}(?:<(.+)>)? for (.+)", head)
        if not parsed:
            raise ValueError(f"unexpected {name} signature on {page}: {signature}")
        rhs, owner = parsed.groups()
        if name == "CheckedEnvArg":
            if owner != "soroban_sdk::Val" or page != "struct.Val.html":
                raise ValueError(f"unexpected raw environment impl on {page}")
        elif not any(m[1] == "trait" and m[4] == name for m in traits.LINK.finditer(header)):
            raise ValueError(f"missing trait provenance on {page}")
        if not any(
            m[1] in ("struct", "enum") and m[3].startswith(m[1] + " soroban_sdk::")
            and posixpath.normpath(posixpath.join(posixpath.dirname(page), m[2])) == page
            for m in traits.LINK.finditer(header)
        ):
            raise ValueError(f"missing SDK type provenance on {page}")
        if rhs is None:
            rhs = owner if name in BINARY else "-"
        yield (name, owner, rhs), signature


def collect(pages):
    signatures = {}
    origins = defaultdict(set)
    for page, doc in pages:
        for key, sig in declarations(page, doc):
            if page in origins[key]:
                raise ValueError(f"duplicate impl on {page}: {sig}")
            if signatures.setdefault(key, sig) != sig:
                raise ValueError(f"contradictory impl: {sig}")
            origins[key].add(page)
    for key, sig in sorted(signatures.items()):
        yield key, sig, sorted(origins[key])


def concrete(ty):
    # The iterator's underlying I depends on the witness. It is inferred
    # from .unwrapped() or .iter(), without naming SDK-private iterators.
    if ty == "soroban_sdk::iter::UnwrappedIter<I, T, E>":
        return "UnwrappedIter<I, T, E>"
    return traits.concrete(ty.removeprefix("soroban_sdk::address_payload::"), "-", {})[0]


def inventory(root):
    index = (root / "index.html").read_text(encoding="utf-8")
    if '<span class="version">30.1.0</span>' not in index or 'data-channel="1.96.0"' not in index:
        raise ValueError("expected Soroban SDK 30.1.0 rustdoc from Rust 1.96.0")
    rows, eligible = [], set()
    for (name, owner, rhs), signature, pages in collect(traits.type_pages(root)):
        key = name, concrete(owner), concrete(rhs)
        scope = EXCLUDED.get(name, "guest")
        if scope == "guest":
            if key in eligible:
                raise ValueError(f"duplicate operation shape: {key}")
            eligible.add(key)
        rows.append((*key, scope, signature, ",".join(pages)))
    return sorted(eligible), rows


def check(eligible, rows):
    selected = sorted(row[:3] for row in rows if row[3] == "guest")
    if selected != eligible or len(set(eligible)) != len(eligible):
        raise ValueError("guest operations differ from the complete inventory")
    totals = Counter(key[0] for key in eligible)
    digest = hashlib.sha256(traits.tsv(rows).encode()).hexdigest()
    if totals != COUNTS or len(rows) != 203 or digest != EXPECTED:
        raise ValueError(f"review SDK operation drift: {totals}, {len(rows)} signatures, sha256 {digest}")


def generate(root, work):
    eligible, rows = inventory(root)
    check(eligible, rows)
    work.mkdir(parents=True, exist_ok=True)
    (work / "operations.tsv").write_text(traits.tsv(eligible), encoding="utf-8")
    (work / "operation-inventory.tsv").write_text(traits.tsv(rows), encoding="utf-8")
    print(f"Found {len(eligible)} direct guest operations, {len(rows) - len(eligible)} exclusions.")
    return eligible


if __name__ == "__main__":
    generate(Path(sys.argv[1]), Path(sys.argv[2]))
