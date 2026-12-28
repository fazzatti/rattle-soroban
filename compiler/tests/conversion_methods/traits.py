"""Inventory the pinned guest SDK's direct conversion and borrowing impls.

Read type pages only, excluding xdr and internal just like catalog/public.rs.
A heading can appear on its source, destination and Env pages. Match their
qualified signatures before assigning one concrete invocation per public impl.
This counts declarations. Calling the methods is a separate test.
"""

import hashlib
import html
import posixpath
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path


COUNTS = {"From": 55, "TryFrom": 6, "Into": 8, "IntoVal": 9, "AsRef": 3, "AsMut": 2, "Borrow": 3}
# Includes bounds, concrete argument types, exclusions and the sorted pages.
# Pin substitutions as well as additions or removals at the same total count.
EXPECTED = "5baee9cef277d67b45712496296bdd3b7fe0dad189bb602153c5c65aba6482f8"
RAW = set("""
AddressObject Bool BytesObject DurationObject DurationSmall DurationVal
ExecutableTagObject I128Object I128Small I128Val I256Object I256Small I256Val
I32Val I64Object I64Small I64Val MapObject MuxedAddressObject Object
StringObject Symbol SymbolError SymbolObject SymbolSmall TimepointObject
TimepointSmall TimepointVal U128Object U128Small U128Val U256Object
U256Small U256Val U32Val U64Object U64Small U64Val VecObject Void
""".split())
TRAIT_PATH = {t: "core::convert::" + t for t in COUNTS}
TRAIT_PATH.update(Borrow="core::borrow::Borrow", IntoVal="soroban_sdk::IntoVal",
                  TryFromVal="soroban_sdk::TryFromVal")
LINK = re.compile(r'<a class="(\w+)" href="([^"]+)"(?: title="([^"]+)")?>([^<]+)</a>')
RUST = "https://doc.rust-lang.org/1.96.0/core/"
SDK = "soroban_sdk::"


def linked(match, page):
    kind, href, title, name = match.groups()
    if kind == "primitive":
        primitive = "unit" if name == "()" else "array" if name == "N" or name.isdigit() else name
        if href != f"{RUST}primitive.{primitive}.html":
            raise ValueError(f"unexpected primitive link on {page}: {href}")
        return name
    if not title or not title.startswith(kind + " ") or not title.endswith("::" + name):
        raise ValueError(f"inconsistent type link on {page}: {title} / {name}")
    path = title.split(" ", 1)[1]
    if kind == "trait" and TRAIT_PATH.get(name) != path:
        raise ValueError(f"unexpected trait {path}")
    crate, *modules, _ = path.split("::")
    location = "/".join(modules + [f"{kind}.{name}.html"])
    if crate == "soroban_sdk":
        resolved = posixpath.normpath(posixpath.join(posixpath.dirname(page), href))
        if resolved != location:
            raise ValueError(f"inconsistent SDK link on {page}: {path} / {href}")
    elif crate != "core" or href != RUST + location:
        raise ValueError(f"unexpected link on {page}: {path} / {href}")
    return name if kind == "trait" else path


def declarations(page, document):
    section = document.partition('<h2 id="trait-implementations"')[2].partition('<h2 id=')[0]
    for block in section.split('<section id="impl-')[1:]:
        name = block.partition("%")[0].partition("-")[0].partition('"')[0]
        if name not in COUNTS:
            continue
        heading = re.match(r'[^"]+" class="impl">.*?<h3 class="code-header">(.*?)</h3>', block, re.S)
        if not heading:
            raise ValueError(f"unexpected {name} heading on {page}")
        traits = [m[4] for m in LINK.finditer(heading[1]) if m[1] == "trait"]
        if not traits or traits[0] != name:
            raise ValueError(f"trait link disagrees with {name} on {page}")
        code = LINK.sub(lambda m: linked(m, page), heading[1])
        code = code.replace('<div class="where">', " ").replace("</div>", "")
        if "<" in code or ">" in code:
            raise ValueError(f"unresolved markup on {page}")
        signature = " ".join(html.unescape(code).split())
        # Error is publicly re-exported from env-common in SDK lib.rs.
        # The unlinked Symbol on Val's page, in contrast, is an env type.
        signature = re.sub(r"(?<![:\w])Error\b", SDK + "Error", signature)
        head = signature.partition(" where ")[0]
        parsed = re.fullmatch(rf"impl(?:<[^>]+>)? {name}<(.+)> for (.+)", head)
        if not parsed:
            raise ValueError(f"unrecognized {name} signature: {signature}")
        arg, owner = parsed.groups()
        if name == "IntoVal":
            env, _, arg = arg.partition(", ")
            if env != SDK + "Env" or not arg:
                raise ValueError(f"unexpected IntoVal environment: {signature}")
        src, dst = (arg, owner) if name in ("From", "TryFrom") else (owner, arg)
        yield (name, src, dst), signature


def exclusion(src, dst):
    types = src + " " + dst
    if SDK + "xdr::" in types:
        if (src, dst) in {
            (SDK + "xdr::ScError", SDK + "Val"),
            ("&" + SDK + "xdr::ScError", SDK + "Val"),
            (SDK + "xdr::Error", SDK + "ConversionError"),
        }:
            return ""
        raise ValueError(f"review XDR conversion: {types}")
    if "core::convert::Infallible" in types:
        return "uninhabited source"
    names = set(re.findall(r"(?<![:\w])[A-Z]\w*\b", types)) - {"K", "V", "T", "N"}
    names = {n for n in names if not n.endswith("_SERIALIZED_SIZE")}
    if names - RAW:
        raise ValueError(f"unresolved public type: {types}")
    return "raw environment" if names else ""


def collect(pages):
    signatures = {}
    occurrences = defaultdict(set)
    for page, document in pages:
        for key, signature in declarations(page, document):
            if page in occurrences[key]:
                raise ValueError(f"duplicate conversion on {page}: {signature}")
            if signatures.setdefault(key, signature) != signature:
                raise ValueError(f"contradictory declarations: {signature}")
            occurrences[key].add(page)
    for key, signature in sorted(signatures.items()):
        yield key, signature, sorted(occurrences[key])


def type_pages(root):
    for path in sorted(root.rglob("*.html")):
        page = path.relative_to(root)
        if {"xdr", "internal"}.intersection(page.parts):
            continue
        if re.fullmatch(r"(struct|enum|type|union)\.\w+\.html", path.name):
            yield page.as_posix(), path.read_text(encoding="utf-8")


def widths(root):
    result = {}
    for path in sorted((root / "crypto").glob("*/constant.*_SERIALIZED_SIZE.html")):
        name = path.name.split(".")[1]
        declaration = re.search(r'<pre class="rust item-decl">(.*?)</pre>', path.read_text(), re.S)
        text = html.unescape(re.sub("<[^>]+>", "", declaration[1])) if declaration else ""
        value = re.fullmatch(rf"pub const {name}: usize = (?:(\d+);|_; // (\d+)usize)", text)
        if not value or name in result:
            raise ValueError(f"ambiguous serialized width: {name}")
        result[name] = value[1] or value[2]
    return result


def concrete(src, dst, sizes):
    # Hash is an opaque SDK return type. Its normal guest width is 32.
    args = dict(sizes, K="u32", V="i32", T="u32", N="32" if "::Hash<" in src else "4")

    def bind(ty):
        ty = re.sub(r"soroban_sdk::(?:crypto::(?:bls12_381::|bn254::)?)?", "", ty)
        for key in re.findall(r"\b\w+_SERIALIZED_SIZE\b", ty):
            if key not in sizes:
                raise ValueError(f"missing width {key}")
        return re.sub(r"\b([TKVN]|\w+_SERIALIZED_SIZE)\b", lambda m: args[m[1]], ty)

    return bind(src), bind(dst)


def inventory(root):
    index = (root / "index.html").read_text(encoding="utf-8")
    if '<span class="version">30.1.0</span>' not in index or 'data-channel="1.96.0"' not in index:
        raise ValueError("expected Soroban SDK 30.1.0 rustdoc from Rust 1.96.0")
    sizes = widths(root)
    all_rows, eligible = [], set()
    for (name, src, dst), signature, pages in collect(type_pages(root)):
        reason = exclusion(src, dst)
        if not reason:
            src, dst = concrete(src, dst, sizes)
            key = (name, src, dst)
            if key in eligible:
                raise ValueError(f"duplicate guest shape {key}")
            eligible.add(key)
        all_rows.append((name, src, dst, reason or "guest", signature, ",".join(pages)))
    return sorted(eligible), all_rows


def tsv(rows):
    return "".join("\t".join(row) + "\n" for row in rows)


def check(eligible, all_rows):
    selected = sorted(row[:3] for row in all_rows if row[3] == "guest")
    if eligible != selected or len(set(eligible)) != len(eligible):
        raise ValueError("guest methods differ from the complete inventory")
    totals = Counter(key[0] for key in eligible)
    digest = hashlib.sha256(tsv(all_rows).encode()).hexdigest()
    if totals != COUNTS or len(all_rows) != 338 or digest != EXPECTED:
        raise ValueError(f"review SDK impl drift: {totals}, {len(all_rows)} signatures, sha256 {digest}")


def generate(root, work):
    eligible, all_rows = inventory(root)
    check(eligible, all_rows)
    work.mkdir(parents=True, exist_ok=True)
    (work / "traits.tsv").write_text(tsv(eligible), encoding="utf-8")
    (work / "trait-inventory.tsv").write_text(tsv(all_rows), encoding="utf-8")
    print(f"Found {len(eligible)} direct guest impls, {len(all_rows) - len(eligible)} exclusions.")
    return eligible


if __name__ == "__main__":
    generate(Path(sys.argv[1]), Path(sys.argv[2]))
