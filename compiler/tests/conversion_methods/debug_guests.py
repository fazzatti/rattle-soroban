"""Bind the pinned Wasm SDK's direct Debug impls to observable guest text."""

import operation_guests as guests
import operations
import traits


HEADER = """extern crate alloc;
use soroban_sdk::{address_payload::AddressPayload, ConversionError, InvokeError};
"""

# Keep a separate allowlist from the full operation digest. A review that
# changes another operation must not silently change the formatter witnesses.
OWNERS = frozenset({
    "Address", "AddressPayload", "Bytes", "BytesN<4>", "ContractExecutable",
    "ContractExecutableRef", "ConversionError", "Duration", "Executable",
    "I256", "InvokeError", "Map<u32, i32>", "MuxedAddress", "String",
    "Symbol", "Timepoint", "U256", "Val", "Vec<u32>",
    "auth::Context", "auth::ContractContext", "auth::CreateContractHostFnContext",
    "auth::CreateContractWithConstructorHostFnContext",
    "Bls12381Fp", "Bls12381Fp2", "Bls12381Fr", "Bls12381G1Affine", "Bls12381G2Affine",
    "Bn254Fp", "Bn254Fr", "Bn254G1Affine", "Bn254G2Affine",
    "events::Events", "logs::Logs", "storage::Storage",
})


def service(owner):
    if owner not in OWNERS:
        raise ValueError(f"unexpected SDK Debug owner: {owner}")
    return guests.SERVICES.get(owner)


def inputs(owner):
    """Choose the host's public sample type, including private error adapters."""
    if service(owner) is not None:
        return "u32"  # Placeholder for the shared ABI. The service comes from Env.
    if owner == "ConversionError":
        return "Error"
    return guests.sample_type(owner)


def guest_method(name, owner):
    lines = []
    item = service(owner)
    parameter = "_raw" if item is not None else "raw"
    if item is None:
        guests.decode(lines, owner, "item", "raw")
        item = "item"
    lines.extend([
        'let text = alloc::format!("{:?}", ' + item + ');',
        "let bytes = Bytes::from_slice(&e, text.as_bytes());",
        "Vec::<Val>::from_array(&e, [bytes.into_val(&e)])",
    ])
    body = "\n        ".join(lines)
    return f"""    pub fn {name}(e: Env, {parameter}: Val) -> Vec<Val> {{
        {body}
    }}
"""


def generate(root, work):
    eligible, rows = operations.inventory(root)
    operations.check(eligible, rows)
    # Debug is recorded separately from the operation guest set. Preserve
    # original generic parameters, trait bounds and source pages verbatim.
    formats = sorted(
        (owner, signature, pages)
        for trait, owner, _, _, signature, pages in rows
        if trait == "Debug"
    )
    owners = [owner for owner, _, _ in formats]
    if owners != sorted(OWNERS):
        raise ValueError(f"review SDK Debug owner drift: {owners}")
    work.mkdir(parents=True, exist_ok=True)
    (work / "formats.tsv").write_text(traits.tsv(formats), encoding="utf-8")
    return owners
