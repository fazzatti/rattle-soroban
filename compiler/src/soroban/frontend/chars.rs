//! A char is local. Conversions to u32 preserve the scalar value,
//! including on a Wasm guest whose pointer width is only 32 bits.
use super::*;
use expr::select;
use numbers::{optional, prefix};
use slices::{calc, compare, num, require};

pub(super) fn literal(c: char) -> Expr {
    num(c as u32).array_view(Ty::Char)
}

fn flag(v: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(v))
}
pub(super) fn between(n: &Expr, lo: u32, hi: u32) -> Expr {
    compare("<=", calc("wrapping_sub", n.clone(), num(lo)), num(hi - lo))
}
fn ascii_lower(x: &Expr) -> Expr {
    select(between(x, 65, 90), calc("^", x.clone(), num(32)), x.clone())
}
pub(super) fn valid(point: &Expr) -> Expr {
    select(
        compare("<=", point.clone(), num(0x10ffff)),
        compare(
            ">",
            calc("wrapping_sub", point.clone(), num(0xd800)),
            num(0x7ff),
        ),
        flag(false),
    )
}

pub(super) fn width(c: &Expr) -> Expr {
    let below = |n| compare("<", c.clone(), num(n));
    select(
        below(0x80),
        num(1),
        select(below(0x800), num(2), select(below(0x10000), num(3), num(4))),
    )
}
pub(super) fn wide(c: &Expr) -> Expr {
    select(compare("<", c.clone(), num(0x10000)), num(1), num(2))
}
pub(super) fn property(c: &Expr, mask: u32) -> Expr {
    let flags = Expr::call(Op::Unicode(Unicode::Properties), vec![c.clone()], Ty::U32);
    compare("!=", calc("&", flags, num(mask)), num(0))
}

// Unicode 17 White_Space is just ten ranges. Unlike ASCII whitespace
// this includes vertical tab. Expanding these tests avoids embedding all
// character properties in a contract that only trims text. The Unicode
// comparison runs this code on every scalar in the pinned toolchain.
pub(super) fn whitespace(x: &Expr, ascii: bool) -> Expr {
    if ascii {
        // Rust excludes vertical tab from the ASCII predicate.
        return select(
            between(x, 9, 13),
            compare("!=", x.clone(), num(11)),
            compare("==", x.clone(), num(32)),
        );
    }
    let exact = |k| compare("==", x.clone(), num(k));
    let low = select(between(x, 9, 13), flag(true), exact(32));
    let mut high = exact(0x3000);
    for hit in [
        exact(0x205f),
        exact(0x202f),
        between(x, 0x2028, 0x2029),
        between(x, 0x2000, 0x200a),
        exact(0x1680),
        exact(0xa0),
        exact(0x85),
    ] {
        high = select(hit, flag(true), high)
    }
    select(compare("<", x.clone(), num(128)), low, high)
}

fn digit(x: &Expr) -> Expr {
    let lower = calc("|", x.clone(), num(32));
    select(
        between(x, 48, 57),
        calc("-", x.clone(), num(48)),
        select(between(&lower, 97, 122), calc("-", lower, num(87)), num(36)),
    )
}

impl Scope<'_> {
    pub(super) fn char_function(&mut self, id: &str, args: Args, hint: Option<&Ty>) -> Res<Expr> {
        let mut code = vec![];
        let out = match (id, args.as_slice()) {
            ("from_u32", [n]) => {
                let n = self.expr(n, Some(&Ty::U32))?;
                let n = self.save(n, &mut code);
                optional(valid(&n), n.array_view(Ty::Char))
            }
            ("from_digit", [n, base]) => {
                let n = self.expr(n, Some(&Ty::U32))?;
                let n = self.save(n, &mut code);
                let base = self.expr(base, Some(&Ty::U32))?;
                let base = self.save(base, &mut code);
                // Unlike to_digit, Rust accepts bases 0 and 1 here.
                require(&mut code, compare("<=", base.clone(), num(36)));
                let start = select(compare("<", n.clone(), num(10)), num(48), num(87));
                optional(
                    compare("<", n.clone(), base),
                    calc("+", n, start).array_view(Ty::Char),
                )
            }
            (_, [first, rest @ ..]) => {
                let recv = self.expr(first, Some(&Ty::Char))?;
                return self.method(recv, id, rest.to_vec(), hint);
            }
            _ => return Err(format!("unknown char function or arguments {id}")),
        };
        Ok(prefix(code, out))
    }
    pub(super) fn char_method(&mut self, recv: Expr, id: &str, args: Args) -> Res<Expr> {
        let mut code = vec![];
        let x = self.save(recv.array_view(Ty::U32), &mut code);
        let result = match (id, args.as_slice()) {
            ("len_utf8", []) => width(&x),
            ("len_utf16", []) => wide(&x),
            ("is_digit" | "to_digit", [base]) => {
                let value = self.expr(base, Some(&Ty::U32))?;
                let base = self.save(value, &mut code);
                require(&mut code, between(&base, 2, 36));
                let n = self.save(digit(&x), &mut code);
                let ok = compare("<", n.clone(), base);
                if id == "is_digit" {
                    ok
                } else {
                    optional(ok, n)
                }
            }
            ("is_alphabetic", []) => property(&x, 1),
            ("is_numeric", []) => property(&x, 2),
            ("is_alphanumeric", []) => property(&x, 3),
            ("is_uppercase", []) => property(&x, 4),
            ("is_lowercase", []) => property(&x, 8),
            ("is_whitespace" | "is_ascii_whitespace", []) => {
                whitespace(&x, id == "is_ascii_whitespace")
            }
            ("is_control", []) => property(&x, 32),
            ("to_ascii_lowercase", []) => ascii_lower(&x).array_view(Ty::Char),
            ("to_ascii_uppercase", []) => {
                select(between(&x, 97, 122), calc("^", x.clone(), num(32)), x).array_view(Ty::Char)
            }
            ("eq_ignore_ascii_case", [rhs]) => {
                let v = self.expr(rhs, Some(&Ty::Char))?;
                let y = self.save(v.array_view(Ty::U32), &mut code);
                compare("==", ascii_lower(&x), ascii_lower(&y))
            }
            (_, []) if id.starts_with("is_ascii") => {
                let ascii = compare("<=", x.clone(), num(127));
                let low = Expr::call(Op::IntCast, vec![x], Ty::U8);
                let b = self
                    .ascii_method(&low, id, &[])?
                    .ok_or_else(|| format!("unknown char predicate {id}"))?;
                select(ascii, b, flag(false))
            }
            _ => return Err(format!("unsupported char method or arguments {id}")),
        };
        Ok(prefix(code, result))
    }
}

// UTF-16 uses a high surrogate for the upper ten bits after removing
// the BMP offset. The second slot is read only for a two-unit scalar.
pub(super) fn utf16(x: &Expr, second: bool) -> Expr {
    let offset = calc("wrapping_sub", x.clone(), num(0x10000));
    let value = if second {
        calc("|", num(0xdc00), calc("&", offset, num(0x3ff)))
    } else {
        select(
            compare("<", x.clone(), num(0x10000)),
            x.clone(),
            calc("|", num(0xd800), calc(">>", offset, num(10))),
        )
    };
    Expr::call(Op::IntCast, vec![value], Ty::U16)
}

pub(super) fn utf8(x: &Expr, n: &Expr) -> Expr {
    let shr = |k| calc(">>", x.clone(), num(k));
    let bits = |tag, k| calc("|", num(tag), shr(k));
    let cont = |k| calc("|", num(128), calc("&", shr(k), num(63)));
    let size = |k| compare("==", n.clone(), num(k));
    let first = select(
        size(1),
        x.clone(),
        select(
            size(2),
            bits(192, 6),
            select(size(3), bits(224, 12), bits(240, 18)),
        ),
    );
    let second = select(size(4), cont(12), select(size(3), cont(6), cont(0)));
    let third = select(size(4), cont(6), cont(0));
    let words = [first, second, third, cont(0)]
        .into_iter()
        .map(|v| Expr::call(Op::IntCast, vec![v], Ty::U8))
        .collect();
    arrays::pack(Ty::U8, words)
}

impl Scope<'_> {
    pub(super) fn encode_scalar(&mut self, m: &syn::ExprMethodCall) -> Res<(borrows::Place, Expr)> {
        let id = m.method.to_string();
        count(&id, m.args.len(), 1)?;
        if self.spec || m.turbofish.is_some() {
            return Err("encode a character in the body with inferred arguments".into());
        }
        let mut code = vec![];
        let x = self.expr(&m.receiver, Some(&Ty::Char))?;
        let x = self.save(x.array_view(Ty::U32), &mut code);
        let (place, dest) = self.mutable_place(&m.args[0])?;
        let dest = self.save(dest, &mut code);
        let narrow = id == "encode_utf8";
        let expected = if narrow { Ty::U8 } else { Ty::U16 };
        if !matches!(dest.ty.sequence(),Some((elem,_)) if *elem==expected)
            || self.locals[place.slot as usize].sequence().is_none()
        {
            return Err(format!("{id} needs a mutable {expected:?} buffer"));
        }
        let start = place.position().ok_or("encode into a contiguous buffer")?;
        let n = self.save(if narrow { width(&x) } else { wide(&x) }, &mut code);
        require(&mut code, compare("<=", n.clone(), arrays::len(&dest)));
        let values = if narrow {
            utf8(&x, &n)
        } else {
            arrays::pack(Ty::U16, vec![utf16(&x, false), utf16(&x, true)])
        };
        let part = self.save(slices::segment(&values, num(0), n.clone()), &mut code);
        let lo = self.save_position(start.clone(), &mut code);
        let hi = self.save_position(calc("+", start, n), &mut code);
        let window = borrows::Place::window(place.slot, lo, hi);
        window.store(self, part.clone(), &mut code);
        let value = if narrow {
            part.array_view(Ty::Text(4))
        } else {
            part
        };
        Ok((window, prefix(code, value)))
    }
}
