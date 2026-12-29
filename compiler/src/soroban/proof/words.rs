//! The SDK accepts exactly 32 bytes for a 256-bit integer, most significant
//! byte first. Keep the expansion in integer arithmetic at fixed offsets so
//! carry and overflow obligations need no 256-bit bit-vector conversion.
use super::*;

pub(super) fn byte(number: &Value, index: &Value) -> Value {
    big_endian_byte(number, &index.raw, 32)
}

pub(super) fn big_endian_byte(number: &Value, index: &Int, width: u32) -> Value {
    let offset = (Int::from(width - 1) - index).simplify();
    if let Some(i) = offset.as_u64().filter(|i| *i < u64::from(width)) {
        let divisor = (ethnum::U256::ONE << (8 * i as u32))
            .to_string()
            .parse::<Int>()
            .unwrap();
        // SMT integer div rounds down with a positive divisor, which also
        // extracts the correct high bytes for negative two's-complement words.
        let part = number.raw.div(divisor).modulo(256);
        return Value::atom(Ty::U32, part.simplify());
    }
    bits::byte(number, &Value::atom(Ty::U32, offset))
}

impl Execution<'_> {
    pub(super) fn read_word(&mut self, bytes: &Value, ty: &Ty, live: &Bool) -> Value {
        self.guard(live, collections::len(bytes).eq(32));
        // A single-word ABI prefix and its field projection are both
        // exact views. Preserve the inverse across those full-width cuts.
        let mut view = bytes;
        while let Term::Collection(op, parts, _) = view.term.as_ref() {
            if matches!(&**op, "u256_val_to_be_bytes" | "i256_val_to_be_bytes")
                && &parts[0].ty == ty
            {
                return parts[0].clone();
            }
            if op != "bytes_slice"
                || parts[1].raw.simplify().as_u64() != Some(0)
                || parts[2].raw.simplify().as_u64() != Some(32)
            {
                break;
            }
            view = &parts[0];
        }
        let mut raw = Int::from(0);
        for i in 0..32 {
            let index = Value::constant(Ty::U32, &i.to_string());
            let part = collections::at(bytes, &index, &Ty::U32);
            // Unknown observations are unconstrained. Retain exactly eight
            // bits without making assumptions on paths that already trapped.
            raw = raw * 256 + part.raw.modulo(256);
        }
        if *ty == Ty::I256 {
            let sign = (ethnum::U256::ONE << 255u32)
                .to_string()
                .parse::<Int>()
                .unwrap();
            raw = raw.ge(&sign).ite(&(&raw - sign * 2), &raw);
        }
        Value::atom(ty.clone(), raw.simplify())
    }
}
