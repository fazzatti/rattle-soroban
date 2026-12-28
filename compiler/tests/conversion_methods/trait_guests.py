"""One executable guest method per public conversion trait implementation."""

# Append to the imports in generate.HEADER, before the contract declaration.
HEADER = """use core::borrow::Borrow;
use soroban_sdk::{xdr::{self, ScError}, ConversionError, InvokeError};
"""


def source(src, lines):
    """Decode the concrete input once, retaining the impl's reference depth."""
    ty = src.removeprefix("&mut ").removeprefix("&")
    borrow = src.removesuffix(ty)
    if ty == "Val":
        return borrow + "raw"
    if ty == "xdr::ScError":
        lines.append("let code: u32 = FromVal::from_val(&e, &raw);")
        return borrow + "ScError::Contract(code)"
    if ty == "xdr::Error":
        # XDR errors are Rust-side values. Never pass one as a guest argument.
        return "xdr::Error::LengthLimitExceeded"
    if ty == "Hash<32>":
        # Hash carries SDK provenance. Only the message comes from the caller.
        lines.append("let message: Bytes = FromVal::from_val(&e, &raw);")
        lines.append("let item = e.crypto().sha256(&message);")
    elif ty == "ConversionError":
        # ConversionError is a unit struct with no SDK object tag.
        lines.append("let error: Error = FromVal::from_val(&e, &raw);")
        lines.append("let item = ConversionError::from(error);")
    else:
        mutable = "mut " if borrow == "&mut " else ""
        lines.append(f"let {mutable}item: {ty} = FromVal::from_val(&e, &raw);")
    return borrow + "item"


def encode(dst):
    if dst == "Val":
        return "out"
    if dst == "ConversionError":
        return "Error::from(out).into_val(&e)"
    if dst == "InvokeError":
        # Both branches succeeded. [Void] distinguishes Abort from [].
        return """match out {
            InvokeError::Contract(code) => Val::from(code),
            InvokeError::Abort => Val::VOID.to_val(),
        }"""
    return "out.into_val(&e)"


def guest_method(name, trait, src, dst):
    lines = []
    arg = source(src, lines)
    encoded = encode(dst)
    if trait == "TryFrom":
        lines.append(f"let reply = <{dst} as TryFrom<{src}>>::try_from({arg});")
        lines.append(f"""match reply {{
            Ok(out) => Vec::<Val>::from_array(&e, [{encoded}]),
            Err(_) => Vec::new(&e),
        }}""")
    else:
        if trait == "From":
            lines.append(f"let out: {dst} = From::from({arg});")
        elif trait == "Into":
            lines.append(f"let out: {dst} = {arg}.into();")
        elif trait == "IntoVal":
            lines.append(f"let out: {dst} = {arg}.into_val(&e);")
        elif trait == "Borrow":
            # Supply exactly &Self. In particular, (&item).borrow() would
            # call the owned impl even when the intended Self is &BytesN.
            if src.startswith("&"):
                lines.append(f"let input: {src} = {arg};")
                arg = "input"
            lines.append(f"let out: &{dst} = (&{arg}).borrow();")
        elif trait == "AsRef":
            lines.append(f"let out: &{dst} = {arg}.as_ref();")
            if dst == "Val":
                encoded = "*out"
        elif trait == "AsMut" and dst == "Val" and src in ("Val", "Error"):
            # Observe the owner after writing a typed input through its view.
            initial = "Val::VOID.to_val()" if src == "Val" else "Error::from_contract_error(1)"
            value = arg if src == "Val" else f"Val::from({arg})"
            lines.append(f"let mut out = {initial};")
            lines.append(f"*<{src} as AsMut<Val>>::as_mut(&mut out) = {value};")
            if src == "Error":
                encoded = "Val::from(out)"
        else:
            raise ValueError(f"unexpected conversion: {trait} {src} -> {dst}")
        lines.append(f"Vec::<Val>::from_array(&e, [{encoded}])")
    body = "\n        ".join(lines)
    param = "_raw" if src == "xdr::Error" else "raw"
    return f"""    pub fn {name}(e: Env, {param}: Val) -> Vec<Val> {{
        {body}
    }}
"""
