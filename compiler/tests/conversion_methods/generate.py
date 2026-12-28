"""Generate real guest calls for SDK conversion implementations.

The input is the pinned Wasm target's rustdoc output. Keep every signature,
including the reason for setting aside a lower-level environment type.
The output workspace is disposable and contains no downloaded user code.
"""

import hashlib
import html
import re
import shutil
import sys
from pathlib import Path

import debug_guests
import operation_guests
import operations
import trait_guests
import traits


# These are raw environment wrappers. Unqualified I256, U256 and Symbol
# also occur in both layers. Only the public SDK spelling has a type link.
INTERNAL = set("""
AddressObject Bool BytesObject DurationObject DurationSmall DurationVal
ExecutableTagObject I128Object I128Small I128Val I256Object I256Small I256Val
I32Val I64Object I64Small I64Val MapObject MuxedAddressObject Object
ScValObjRef ScValObject StringObject SymbolObject SymbolSmall SymbolStr
TimepointObject TimepointSmall TimepointVal U128Object U128Small U128Val
U256Object U256Small U256Val U32Val U64Object U64Small U64Val VecObject Void
""".split())


# Digest of the complete, sorted rows, including concrete bindings, generic
# constraints, associated errors and links resolved against the guest SDK.
EXPECTED = "9eccda247bc9b7721404fc9895332fe3607d3c294403c67f9dc69da50ca7f902"
TRAIT_PAGE = "trait.TryFromVal.html"
IMPLEMENTATION = '<section id="impl-'


def linked(match):
    kind, href, title, name = match.groups()
    # Rustdoc sometimes links a whole generic tuple or reference. The
    # existing type-page validator handles single primitives and arrays.
    if kind == "primitive" and (
        (href == traits.RUST + "primitive.tuple.html" and name.startswith("(T"))
        or (href == traits.RUST + "primitive.reference.html" and name.startswith("&amp;"))
    ):
        return name
    if kind in ("trait", "associatedtype"):
        # Associated types appear as Self::Error or <T as Trait>::Error.
        # Resolve the trait, preserving the relative Error in the signature.
        owner = href.removesuffix("#associatedtype.Error")
        base = "core::" if owner.startswith(traits.RUST) else traits.SDK
        target = re.fullmatch(r"((?:\w+/)*)trait\.(\w+)\.html", owner.removeprefix(traits.RUST))
        if not target:
            raise ValueError(f"unexpected trait target: {href}")
        path = base + target[1].replace("/", "::") + target[2]
        if kind == "trait" and href == owner and title == "trait " + path and path.endswith("::" + name):
            return path
        if (kind == "associatedtype" and href != owner and name == "Error"
                and title == f"type {path}::Error"):
            return name
        raise ValueError(f"unexpected trait link: {href} / {title}")
    return traits.linked(match, TRAIT_PAGE)


def declaration(heading):
    code = heading.replace('<div class="where">', " ").replace("</div>", "")
    code = code.replace('<a href="#associatedtype.Error" class="associatedtype">Error</a>', "Error")
    code = code.replace('<a href="#tymethod.try_from_val" class="fn">try_from_val</a>', "try_from_val")
    code = traits.LINK.sub(linked, code)
    if "<" in code or ">" in code:
        raise ValueError(f"unresolved TryFromVal markup: {code}")
    return " ".join(html.unescape(code).split())


def inventory(page):
    # Keep each impl's own items together. Some rustdoc sections list
    # just the associated error, omitting the required method's rendering.
    trait, *impls = page.split(IMPLEMENTATION)
    if len(impls) != 387:
        raise ValueError(f"SDK 30.1.0 TryFromVal inventory changed ({len(impls)} impls)")
    required = re.search(r'<section id="tymethod\.try_from_val" class="method">'
                         r'<h4 class="code-header">(.*?)</h4>', trait, re.S)
    if not required:
        raise ValueError("missing required TryFromVal method")
    required_signature = declaration(required[1])
    seen = {}
    excluded = []
    full = []
    signatures = set()
    for block in impls:
        match = re.match(r'TryFromVal[^"]+" class="impl">.*?<h3 class="code-header">(.*?)</h3>', block, re.S)
        items = re.findall(r'<h4 class="code-header">(.*?)</h4>', block, re.S)
        if not match or len(items) not in (1, 2):
            raise ValueError(f"unexpected TryFromVal implementation: {block[:100]}")
        heading = match[1]
        qualified = declaration(heading)
        error = declaration(items[0])
        method = declaration(items[1]) if len(items) == 2 else required_signature
        origin = "impl" if len(items) == 2 else "trait"
        if not error.startswith("type Error = ") or not method.startswith("fn try_from_val("):
            raise ValueError(f"unexpected items in {qualified}")
        if qualified in signatures:
            raise ValueError(f"duplicate TryFromVal signature: {qualified}")
        signatures.add(qualified)

        # Use the head for the existing short witness table and concrete
        # calls. The complete row below retains all bounds and namespaces.
        head = heading.partition('<div class="where">')[0]
        text = " ".join(html.unescape(re.sub("<[^>]+>", "", head)).split())
        _, signature = text.split("TryFromVal<", 1)
        env, types = signature.split(", ", 1)
        src, dst = types.split("> for ")
        internal = set(re.findall(r"\b\w+\b", types)) & INTERNAL
        for name in ("I256", "U256", "Symbol"):
            occurrences = len(re.findall(rf"\b{name}\b", types))
            linked_count = head.count(f'href="struct.{name}.html"')
            if occurrences > linked_count:
                internal.add(name)
        if env not in ("E", "Env"):
            raise ValueError(text)
        reason = ",".join(sorted(internal))
        if internal:
            excluded.append(reason + "\t" + text)
        else:
            src, dst = concrete(src, dst)
            if (src, dst) in seen:
                raise ValueError(f"duplicate guest conversion: {src} to {dst}")
            seen[src, dst] = text
        scope = "raw environment" if internal else "guest"
        full.append((src, dst, scope, reason, qualified, error, origin, method, text))
    return seen, sorted(excluded), sorted(full)


def check(seen, excluded, full):
    # Match the compact witness and exclusion tables to the pinned rows.
    # A changed mapping can otherwise preserve the number of signatures.
    selected = [((row[0], row[1]), row[8]) for row in full if row[2] == "guest"]
    raw = sorted(row[3] + "\t" + row[8] for row in full if row[2] == "raw environment")
    if sorted(seen.items()) != selected or sorted(excluded) != raw:
        raise ValueError("conversion tables differ from full TryFromVal inventory")
    digest = hashlib.sha256(traits.tsv(full).encode()).hexdigest()
    if len(seen) != 231 or len(excluded) != 156 or len(full) != 387 or digest != EXPECTED:
        raise ValueError(f"review TryFromVal drift: {len(seen)} guest, {len(excluded)} raw, sha256 {digest}")


def concrete(src, dst):
    # Instantiate each const and type parameter. Every tuple field has the
    # same type and the caller supplies a different value at each position.
    width = len(re.findall(r"\bT[0-9]+\b", src + dst))
    bindings = {"T": "u32", "K": "u32", "V": "i32", "R": "Error", "N": str(width or 4)}

    def bind(ty):
        ty = re.sub(r"\bT[0-9]+\b", "u32", ty.replace("soroban_sdk::", ""))
        return re.sub(r"\b[TKVRN]\b", lambda m: bindings[m[0]], ty)

    return bind(src), bind(dst)


def guest_method(name, src, dst):
    # Keep the outer ABI the same even for (), private Rust types and Error.
    # [] is a recoverable conversion failure and [Void] is a success.
    ty = src.removeprefix("&")
    setup = []
    arg = "raw"
    if src == "&str":
        arg = '"Code"'
    elif src == "&[u8]":
        setup.append('let code = *b"Code";')
        arg = "&code[..]"
    elif ty.startswith("[Val;"):
        count = int(ty[6:-1])
        words = ", ".join(f"words.get_unchecked({i})" for i in range(count))
        if count:
            setup.append("let words: Vec<Val> = FromVal::from_val(&e, &raw);")
        setup.append(f"let row: {ty} = [{words}];")
        arg = "row"
    elif ty != "Val":
        setup.append(f"let item: {ty} = FromVal::from_val(&e, &raw);")
        arg = "item"
    if src.startswith("&") and src not in ("&str", "&[u8]"):
        arg = "&" + arg
    setup.append(f"let reply = <{dst} as TryFromVal<Env, {src}>>::try_from_val(&e, &{arg});")
    encoded = "out" if dst == "Val" else "out.into_val(&e)"
    if dst.startswith("[Val;"):
        encoded = "Vec::<Val>::from_array(&e, out).into_val(&e)"
    lines = "\n        ".join(setup)
    param = "_raw" if "raw" not in lines else "raw"
    return f"""    pub fn {name}(e: Env, {param}: Val) -> Vec<Val> {{
        {lines}
        match reply {{
            Ok(out) => Vec::<Val>::from_array(&e, [{encoded}]),
            Err(_) => Vec::new(&e),
        }}
    }}
"""


HEADER = """#![no_std]
#![allow(unused_imports, deprecated)]
use soroban_sdk::{
    contract, contractimpl, Address, Bytes, BytesN, ContractExecutable,
    ContractExecutableRef, Duration, Env, Error, Executable, FromVal, I256,
    IntoVal, Map, MuxedAddress, String, Symbol, Timepoint, TryFromVal, U256, Val, Vec,
    auth::{Context, ContractContext, CreateContractHostFnContext,
        CreateContractWithConstructorHostFnContext, InvokerContractAuthEntry,
        SubContractInvocation},
    crypto::{
        bls12_381::{Bls12381Fp, Bls12381Fp2, Bls12381Fr, Bls12381G1Affine, Bls12381G2Affine},
        bn254::{Bn254Fp, Bn254Fr, Bn254G1Affine, Bn254G2Affine},
    },
};

#[contract]
pub struct Conversions;

#[contractimpl]
impl Conversions {
"""


def generate(doc, work):
    parity = Path(__file__).resolve().parents[1] / "parity"
    source = work / "source"
    source.mkdir()
    guests = {f"cv{i}": [] for i in range(8)}
    seen, excluded, declarations = inventory(doc.read_text(encoding="utf-8"))
    check(seen, excluded, declarations)
    (work / "try-from-val.tsv").write_text(traits.tsv(declarations), encoding="utf-8")
    with (work / "conversions.tsv").open("w") as table, (work / "inventory.tsv").open("w") as full:
        for i, (src, dst) in enumerate(sorted(seen)):
            guest = f"cv{i % len(guests)}"
            name = f"convert_{i:03}"
            guests[guest].append(guest_method(name, src, dst))
            print(guest, name, src, dst, sep="\t", file=table)
            print(guest, name, seen[src, dst], sep="\t", file=full)
        impls = traits.generate(doc.parent, work)
        for i, (trait, src, dst) in enumerate(impls):
            guest = f"cvt{i % 3}"
            snake = re.sub(r"(?<!^)([A-Z])", r"_\1", trait).lower()
            name = f"{snake}_{i:03}"
            guests.setdefault(guest, []).append(trait_guests.guest_method(name, trait, src, dst))
            print(guest, name, src, dst, sep="\t", file=table)
        ops = operations.generate(doc.parent, work)
        for i, (trait, owner, rhs) in enumerate(ops):
            guest = f"cvop{i % 5}"
            name = operation_guests.method_name(i, trait)
            src, dst = operation_guests.inputs(trait, owner, rhs)
            guests.setdefault(guest, []).append(operation_guests.guest_method(name, trait, owner, rhs))
            print(guest, name, src, dst, sep="\t", file=table)
        formats = debug_guests.generate(doc.parent, work)
        for i, owner in enumerate(formats):
            guest = f"cvfmt{i % 2}"
            name = f"debug_{i:03}"
            guests.setdefault(guest, []).append(debug_guests.guest_method(name, owner))
            print(guest, name, debug_guests.inputs(owner), "Bytes", sep="\t", file=table)
    (work / "environment.tsv").write_text("\n".join(excluded) + "\n")
    # Inherit the exact SDK pin, lockfile and optimized profile of the pairs.
    manifest = (parity / "Cargo.toml").read_text()
    workspace = '[workspace]\nmembers = ["cv*"]\nresolver = "2"\n\n'
    (source / "Cargo.toml").write_text(workspace + manifest[manifest.index("[workspace.dependencies]"):])
    shutil.copyfile(parity / "Cargo.lock", source / "Cargo.lock")
    package = (parity / "extensions/Cargo.toml").read_text()
    for guest, methods in guests.items():
        path = source / guest
        path.mkdir()
        cargo = package.replace("reference-extensions", "reference-" + guest)
        if guest.startswith("cvop"):
            # AddressPayload is part of the opt-in guest surface.
            cargo = cargo.replace("workspace = true }", 'workspace = true, features = ["hazmat"] }')
        elif guest.startswith("cvfmt"):
            cargo = cargo.replace("workspace = true }", 'workspace = true, features = ["alloc", "hazmat"] }')
        (path / "Cargo.toml").write_text(cargo)
        header = HEADER
        if guest.startswith("cvt"):
            header = header.replace("#[contract]", trait_guests.HEADER + "\n#[contract]")
        elif guest.startswith("cvop"):
            header = header.replace("#[contract]", operation_guests.HEADER + "\n#[contract]")
        elif guest.startswith("cvfmt"):
            header = header.replace("#[contract]", debug_guests.HEADER + "\n#[contract]")
        (path / "lib.rs").write_text(header + "\n".join(methods) + "}\n")
    print(f"Generated {len(seen) + len(impls)} SDK conversions, {len(ops)} operations "
          f"and {len(formats)} Debug implementations in {len(guests)} guests. "
          f"Recorded {len(excluded)} raw environment implementations separately.")


if __name__ == "__main__":
    generate(Path(sys.argv[1]), Path(sys.argv[2]))
