//! Decimal parsing and primitive from_str_radix share one digit loop.
use super::*;

// Separate base validation and cutoffs from the digit loop. Save a
// computed base after the text, even on an empty string. Rust traps
// on an invalid base before it classifies the input.
pub(super) enum Radix {
    Known(u32),
    Runtime(Expr),
}

struct Limits {
    base: Expr,
    bound: Bound,
    alphabetic: bool,
}

enum Bound {
    Magnitude(Expr),
    Cutoff {
        factor: Expr,
        cutoff: Expr,
        remainder: Expr,
    },
}

fn cast(v: Expr, t: &Ty) -> Expr {
    if &v.ty == t {
        v
    } else {
        Expr::call(Op::IntCast, vec![v], t.clone())
    }
}

impl Radix {
    fn limits(
        self,
        scope: &mut Scope<'_>,
        primitive: &Ty,
        unsigned: &Ty,
        negative: &Expr,
        code: &mut Code,
    ) -> Limits {
        let (width, signed) = primitive.integer().unwrap();
        let max = u128::MAX >> (128 - width + u32::from(signed));
        let min_abs = max + u128::from(signed);
        let lit = |n| Expr::literal(unsigned.clone(), n);
        let by_sign = |positive: u128, negative_abs: u128, t: &Ty| {
            let varies = positive != negative_abs;
            let positive = Expr::literal(t.clone(), positive);
            let negative_limit = Expr::literal(t.clone(), negative_abs);
            if varies {
                select(negative.clone(), negative_limit, positive)
            } else {
                positive
            }
        };
        let (base, known) = match self {
            Self::Known(radix) => (num(radix), Some(radix)),
            Self::Runtime(expr) => {
                let base = scope.save(expr, code);
                slices::require(code, between(base.clone(), num(2), num(36)));
                (base, None)
            }
        };
        let bound = if width < 32 {
            Bound::Magnitude(if signed {
                scope.save(by_sign(max, min_abs, unsigned), code)
            } else {
                lit(max)
            })
        } else if let Some(radix) = known {
            let d = u128::from(radix);
            Bound::Cutoff {
                factor: lit(d),
                cutoff: by_sign(max / d, min_abs / d, unsigned),
                remainder: by_sign(max % d, min_abs % d, &Ty::U32),
            }
        } else {
            let factor = scope.save(cast(base.clone(), unsigned), code);
            let limit = scope.save(by_sign(max, min_abs, unsigned), code);
            let div = |op: &str| {
                Expr::call(
                    Op::Arithmetic(op.into()),
                    vec![limit.clone(), factor.clone()],
                    unsigned.clone(),
                )
            };
            let cutoff = scope.save(div("/"), code);
            let remainder = scope.save(cast(div("%"), &Ty::U32), code);
            Bound::Cutoff {
                factor,
                cutoff,
                remainder,
            }
        };
        Limits {
            base,
            bound,
            alphabetic: known.is_none_or(|radix| radix > 10),
        }
    }
}

fn digit(scope: &mut Scope<'_>, b: Expr, alphabetic: bool, code: &mut Code) -> Expr {
    if !alphabetic {
        return scope.save(calc("wrapping_sub", b, num(48)), code);
    }
    let byte = scope.save(b, code);
    let digit = scope.save(calc("wrapping_sub", byte.clone(), num(48)), code);
    let lower = calc("|", byte, num(32));
    let index = scope.save(calc("wrapping_sub", lower, num(97)), code);
    let letter = select(
        compare("<", index.clone(), num(26)),
        calc("wrapping_add", index, num(10)),
        num(36),
    );
    scope.save(
        select(compare("<", digit.clone(), num(10)), digit, letter),
        code,
    )
}

fn word(target: &Ty) -> (&Ty, bool) {
    match target {
        Ty::NonZero(t) => (t, true),
        t => (t, false),
    }
}

// A literal can use the selected primitive's exact parser at compile
// time. Use the guest width for usize/isize, including on a 64-bit host.
pub(super) fn literal_number(text: &str, t: &Ty, radix: u32, target: &Ty) -> Expr {
    use std::num::IntErrorKind;
    let (primitive, nonzero) = word(t);
    let parsed = match primitive {
        Ty::U8 => u8::from_str_radix(text, radix).map(|v| v.to_string()),
        Ty::I8 => i8::from_str_radix(text, radix).map(|v| v.to_string()),
        Ty::U16 => u16::from_str_radix(text, radix).map(|v| v.to_string()),
        Ty::I16 => i16::from_str_radix(text, radix).map(|v| v.to_string()),
        Ty::U32 => u32::from_str_radix(text, radix).map(|v| v.to_string()),
        Ty::I32 => i32::from_str_radix(text, radix).map(|v| v.to_string()),
        Ty::U64 => u64::from_str_radix(text, radix).map(|v| v.to_string()),
        Ty::I64 => i64::from_str_radix(text, radix).map(|v| v.to_string()),
        Ty::I128 => i128::from_str_radix(text, radix).map(|v| v.to_string()),
        _ => u128::from_str_radix(text, radix).map(|v| v.to_string()),
    };
    match parsed {
        Ok(n) if nonzero && n == "0" => failure(num(ZERO), target),
        Ok(n) => {
            let value = Expr::literal(primitive.clone(), n);
            success(
                if nonzero {
                    value.array_view(t.clone())
                } else {
                    value
                },
                target,
            )
        }
        Err(e) => failure(
            num(match e.kind() {
                IntErrorKind::Empty => EMPTY,
                IntErrorKind::PosOverflow => POSITIVE,
                IntErrorKind::NegOverflow => NEGATIVE,
                _ => INVALID,
            }),
            target,
        ),
    }
}

fn wrapped(op: &str, x: Expr, y: Expr) -> Expr {
    let ty = x.ty.clone();
    Expr::call(Op::Arithmetic(format!("wrapping_{op}")), vec![x, y], ty)
}

pub(super) fn integer(
    scope: &mut Scope<'_>,
    input: &Expr,
    t: &Ty,
    target: &Ty,
    radix: Radix,
    code: &mut Code,
) -> Res<Expr> {
    let (primitive, nonzero) = word(t);
    let (bits, signed) = primitive.integer().unwrap();
    let unsigned = match bits {
        8 | 16 | 32 => Ty::U32,
        64 => Ty::U64,
        _ => Ty::U128,
    };
    let lit = |n: u128| Expr::literal(unsigned.clone(), n);
    let length = scope.save(arrays::len(input), code);
    let empty = scope.save(compare("==", length.clone(), num(0)), code);
    let lead = scope.save(select(empty.clone(), num(0), byte_at(input, num(0))), code);
    let negative = if signed {
        scope.save(compare("==", lead.clone(), num(45)), code)
    } else {
        flag(false)
    };
    let sign = select(negative.clone(), flag(true), compare("==", lead, num(43)));
    let cursor = Local::new(scope, select(sign, num(1), num(0)), code);
    let sign_only = compare("==", cursor.get(), length.clone());
    let status = Local::new(
        scope,
        select(empty, num(EMPTY), select(sign_only, num(INVALID), num(0))),
        code,
    );
    let value = Local::new(scope, lit(0), code);
    let limits = radix.limits(scope, primitive, &unsigned, &negative, code);
    let mut step = vec![];
    let digit = digit(
        scope,
        byte_at(input, cursor.get()),
        limits.alphabetic,
        &mut step,
    );
    let invalid = compare(">=", digit.clone(), limits.base.clone());
    let reason = select(negative.clone(), num(NEGATIVE), num(POSITIVE));
    let classify = |overflow| {
        status.set(select(
            invalid,
            num(INVALID),
            select(overflow, reason, num(0)),
        ))
    };
    match limits.bound {
        Bound::Magnitude(limit) => {
            // The previous step succeeded. For a valid digit the result
            // is at most 65535 * 36 + 35, so one u32 comparison suffices.
            // An invalid byte below '0' can wrap in the decimal fast path.
            // Discard its arithmetic and report InvalidDigit first.
            let next = wrapped("add", wrapped("mul", value.get(), limits.base), digit);
            step.extend(value.set(next));
            step.extend(classify(compare(">", value.get(), limit)));
        }
        Bound::Cutoff {
            factor,
            cutoff,
            remainder,
        } => {
            let large = compare(">", value.get(), cutoff.clone());
            let edge = both(
                compare("==", value.get(), cutoff),
                compare(">", digit.clone(), remainder),
            );
            step.extend(classify(select(large, flag(true), edge)));
            let digit = cast(digit, &unsigned);
            let next = wrapped("add", wrapped("mul", value.get(), factor), digit);
            step.extend(value.set(next));
        }
    }
    step.extend(cursor.set(calc("+", cursor.get(), num(1))));
    step.extend(Expr::void().code);
    let guard = both(
        compare("<", cursor.get(), length),
        compare("==", status.get(), num(0)),
    );
    let cap = input.ty.sequence().unwrap().1;
    let limit = (cap <= 64).then_some(cap);
    let body = expr::bounded(guard.code, step, limit)?;
    code.extend(control::scoped(body));
    code.push(Step::Drop);
    let raw = if signed {
        select(negative, wrapped("sub", lit(0), value.get()), value.get())
    } else {
        value.get()
    };
    let parsed = cast(raw, primitive);
    let accepted = if nonzero {
        select(
            compare("==", value.get(), lit(0)),
            failure(num(ZERO), target),
            success(parsed.array_view(t.clone()), target),
        )
    } else {
        success(parsed, target)
    };
    Ok(select(
        compare("==", status.get(), num(0)),
        accepted,
        failure(status.get(), target),
    ))
}
