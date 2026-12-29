//! Evaluate a closed initializer after normal type checking. Only integer
//! intermediates at most 128 bits wide reach this evaluator. There are no
//! function calls, host reads, control effects or captured locals.
use super::*;
use ethnum::I256;

#[cfg(feature = "compiler")]
mod aggregates;
#[cfg(feature = "compiler")]
mod forward;
#[cfg(feature = "compiler")]
mod immediate;
#[cfg(feature = "compiler")]
mod objects;
#[cfg(feature = "compiler")]
pub(in crate::soroban) fn simplify(p: &mut Program) {
    aggregates::simplify(p);
    immediate::simplify(p);
}

// Only the trait resolver emits Owner::Trait::NAME keys. Check their
// initializers once, even if no exported method reads them. A closed
// initializer must never capture a method's parameter of the same name.
pub(super) fn trait_values(defs: &Defs) -> Res<BTreeMap<String, Expr>> {
    let mut keys = defs
        .constants
        .keys()
        .filter(|key| key.matches("::").nth(1).is_some())
        .peekable();
    if keys.peek().is_none() {
        return Ok(BTreeMap::new());
    }
    let sig = Signature {
        args: vec![],
        borrows_input: false,
        ret: Ty::Void,
        has_output: false,
        client_result: false,
        client_wrapper: false,
        public: false,
    };
    let mut schema = storage::Schema::default();
    let mut instances = specialize::Instances::default();
    let mut inference = inference::Inference::default();
    let mut scope = empty_scope(
        defs,
        &sig,
        &syn::parse_quote!({}),
        &mut schema,
        &mut instances,
        &mut inference,
    );
    let mut values = BTreeMap::new();
    for key in keys {
        let value = scope
            .local(key, None)
            .map_err(|e| format!("constant {key}: {e}"))?;
        values.insert(key.clone(), value);
    }
    Ok(values)
}

fn truncate(x: I256, bits: u32, signed: bool) -> I256 {
    if signed {
        (x << (256 - bits)) >> (256 - bits)
    } else {
        x & ((I256::ONE << bits) - I256::ONE)
    }
}

fn binary(op: &str, a: I256, b: I256, ty: &Ty) -> Res<I256> {
    let (bits, signed) = ty.integer().unwrap();
    let overflow = || format!("overflow in constant {a} {op} {b} for {ty:?}");
    let value = match op {
        "+" => a + b,
        "-" => a - b,
        "*" => a.checked_mul(b).ok_or_else(overflow)?,
        "midpoint" => (a + b) / I256::from(2),
        "abs_diff" => (a - b).abs(),
        "wrapping_add" => truncate(a + b, bits, signed),
        "wrapping_sub" => truncate(a - b, bits, signed),
        // The upper half of a full unsigned product is irrelevant here.
        "wrapping_mul" => truncate(a.wrapping_mul(b), bits, signed),
        "pow" => a.checked_pow(b.as_u32()).ok_or_else(overflow)?,
        "wrapping_pow" => truncate(a.wrapping_pow(b.as_u32()), bits, signed),
        "saturating_add" | "saturating_sub" | "saturating_mul" => {
            // All signed products of two primitives fit i256. A u128
            // product above i256::MAX is already past the upper bound.
            let limit = I256::ONE << (bits - u32::from(signed));
            let lo = if signed { -limit } else { I256::ZERO };
            let n = match op {
                "saturating_add" => a + b,
                "saturating_sub" => a - b,
                _ => a.checked_mul(b).unwrap_or(I256::MAX),
            };
            n.clamp(lo, limit - I256::ONE)
        }
        "/" | "%" | "rem_euclid" => {
            if b == I256::ZERO {
                return Err("division by zero in constant".into());
            }
            if signed && b == I256::MINUS_ONE && a == -(I256::ONE << (bits - 1)) {
                return Err(overflow());
            }
            match op {
                "/" => a / b,
                "%" => a % b,
                _ => a.rem_euclid(b),
            }
        }
        "<<" | ">>" => {
            if b < I256::ZERO || b >= I256::from(bits) {
                return Err(overflow());
            }
            let shifted = if op == "<<" {
                a << b.as_u32()
            } else {
                a >> b.as_u32()
            };
            truncate(shifted, bits, signed)
        }
        "&" => a & b,
        "|" => a | b,
        "^" => a ^ b,
        "min" => a.min(b),
        "max" => a.max(b),
        _ => return Err(format!("unsupported constant operation {op}")),
    };
    if value != truncate(value, bits, signed) {
        return Err(overflow());
    }
    Ok(value)
}

// Permit the common const N: NonZeroU32 = NonZeroU32::new(2).unwrap()
// in addition to associated constants. A failing unwrap cannot match.
fn word_literal(value: &Expr) -> bool {
    matches!(
        value.ty,
        Ty::NonZero(_) | Ty::Wrapping(_) | Ty::Saturating(_)
    ) && matches!(
        value.code.as_slice(),
        [
            Step::Call(Call {
                op: Op::Literal(_),
                ..
            }),
            Step::Call(Call {
                op: Op::Representation,
                ..
            })
        ] | [
            Step::Call(Call {
                op: Op::Literal(_),
                ..
            }),
            Step::Call(Call {
                op: Op::Representation,
                ..
            }),
            Step::Call(Call { op: Op::Wrap, .. }),
            Step::Call(Call { op: Op::Unwrap, .. })
        ]
    )
}

pub(super) fn fold(value: Expr) -> Res<Expr> {
    // Soroban's spec_xdr functions produce a closed [u8; N] backed by
    // literal XDR. Accept its typed array view, never a computed buffer.
    let spec = matches!(&value.ty, Ty::Array(item, _) if **item == Ty::U8)
        && matches!(
            &value.code[..],
            [
                Step::Call(Call {
                    op: Op::Data(_),
                    ..
                }),
                Step::Call(Call {
                    op: Op::Representation,
                    ..
                }),
            ]
        );
    if spec || word_literal(&value) {
        return Ok(value);
    }
    if matches!(
        value.code.as_slice(),
        [Step::Call(Call {
            op: Op::Literal(_) | Op::Data(_),
            ..
        })]
    ) {
        return Ok(value);
    }
    let invalid = "constants must be literals or closed integer arithmetic";
    let mut stack: Vec<I256> = vec![];
    for step in value.code {
        let Step::Call(call) = step else {
            return Err(invalid.into());
        };
        if !call.ret.primitive() {
            return Err(invalid.into());
        }
        let n = match call.op {
            Op::Literal(n) => n.parse::<I256>().map_err(|_| invalid)?,
            Op::Arithmetic(op) => {
                let b = stack.pop().unwrap();
                let a = stack.pop().unwrap();
                binary(&op, a, b, &call.ret)?
            }
            Op::Bits(
                op @ (BitOp::Population
                | BitOp::Leading
                | BitOp::Trailing
                | BitOp::ReverseBits
                | BitOp::SwapBytes),
            ) => {
                let (bits, signed) = call.args[0].integer().unwrap();
                let pattern = truncate(stack.pop().unwrap(), bits, false).as_u128();
                let pad = 128 - bits;
                match op {
                    BitOp::Population => I256::from(pattern.count_ones()),
                    BitOp::Leading => I256::from(pattern.leading_zeros() - pad),
                    BitOp::Trailing => I256::from(pattern.trailing_zeros().min(bits)),
                    _ => {
                        let reversed = if op == BitOp::ReverseBits {
                            pattern.reverse_bits()
                        } else {
                            pattern.swap_bytes()
                        };
                        truncate(I256::from(reversed >> pad), bits, signed)
                    }
                }
            }
            Op::Bits(BitOp::Rotate { left }) => {
                let (bits, signed) = call.ret.integer().unwrap();
                let n = stack.pop().unwrap().as_u32();
                let k = (if left { n } else { n.wrapping_neg() }) & (bits - 1);
                let x = truncate(stack.pop().unwrap(), bits, false);
                // Work in the wider unsigned pattern so k == 0 also
                // admits the complementary right shift by the full width.
                truncate((x << k) | (x >> (bits - k)), bits, signed)
            }
            Op::IntCast => {
                let (bits, signed) = call.ret.integer().unwrap();
                truncate(stack.pop().unwrap(), bits, signed)
            }
            _ => return Err(invalid.into()),
        };
        stack.push(n);
    }
    Ok(Expr::literal(value.ty, stack[0]))
}
