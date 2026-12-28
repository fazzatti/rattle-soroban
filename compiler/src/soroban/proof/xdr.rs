//! Protocol ScVal XDR for fixed-width guest scalars. The header is the
//! big-endian XDR discriminant, not the SDK's internal Val tag. Preserve
//! the inverse only for a successful serialization of a known typed value.
//! Arbitrary bytes and raw words retain the opaque host model.
use super::*;
use stellar_xdr::ScValType;

pub(super) struct Scalar<'a> {
    value: &'a Value,
    tag: ScValType,
    width: u32,
}

pub(super) fn scalar(word: &Value) -> Option<Scalar<'_>> {
    let Term::Wrapped(value) = word.term.as_ref() else {
        return None;
    };
    let tag = match &value.ty {
        Ty::Void => ScValType::Void,
        Ty::Bool => ScValType::Bool,
        Ty::U32 => ScValType::U32,
        Ty::I32 => ScValType::I32,
        Ty::U64 => ScValType::U64,
        Ty::I64 => ScValType::I64,
        Ty::Timepoint => ScValType::Timepoint,
        Ty::Duration => ScValType::Duration,
        Ty::U128 => ScValType::U128,
        Ty::I128 => ScValType::I128,
        Ty::U256 => ScValType::U256,
        Ty::I256 => ScValType::I256,
        _ => return None,
    };
    let width = match value.ty {
        Ty::Void => 0,
        Ty::Bool => 4,
        _ => value.ty.integer().unwrap().0 / 8,
    };
    Some(Scalar { value, tag, width })
}

impl Scalar<'_> {
    pub(super) fn len(&self) -> Int {
        Int::from(4 + self.width)
    }

    pub(super) fn byte(&self, index: &Value) -> Value {
        // Each supported discriminant is below 256. The first three
        // bytes of the four-byte big-endian header are therefore zero.
        let header = index
            .raw
            .eq(3)
            .ite(&Int::from(self.tag as u32), &Int::from(0));
        let data = match self.value.ty {
            Ty::Void => Int::from(0),
            Ty::Bool => index.raw.eq(7).ite(&self.value.raw, &Int::from(0)),
            _ => words::big_endian_byte(self.value, &(&index.raw - 4), self.width).raw,
        };
        Value::atom(Ty::U32, index.raw.lt(4).ite(&header, &data).simplify())
    }
}

pub(super) fn decoded(mut bytes: &Value) -> Option<Value> {
    while let Term::Collection(op, parts, size) = bytes.term.as_ref() {
        if op == "serialize_to_bytes" {
            // This term is created only for the supported scalar set.
            // Deserializing an object may assign a different handle.
            let mut value = parts[0].clone();
            value.local_bits = None;
            return Some(value);
        }
        if op != "bytes_slice"
            || parts[1].raw.simplify().as_u64() != Some(0)
            || size.simplify() != collections::len(&parts[0]).simplify()
        {
            break;
        }
        bytes = &parts[0];
    }
    None
}

#[cfg(test)]
#[path = "../../../tests/internal/scalar_xdr.rs"]
mod tests;
