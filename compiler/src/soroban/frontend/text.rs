//! Byte boundaries for local Rust strings. A scan consumes the longest
//! well-formed prefix and at most one malformed sequence. In particular,
//! a non-continuation belongs to the next chunk, even if it is itself bad.
mod parse;
pub(super) mod search;
use super::*;
use expr::select;
use iterators::Local;
use slices::{calc, compare, num};

fn bytes(cap: u32) -> Ty {
    Ty::Slice(Box::new(Ty::U8), cap)
}
pub(super) fn chunk_fields(cap: u32) -> Ty {
    Ty::Tuple(vec![Ty::Text(cap), bytes(cap)])
}
fn flag(v: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(v))
}
fn both(a: Expr, b: Expr) -> Expr {
    select(a, b, flag(false))
}
fn between(x: Expr, lo: Expr, hi: Expr) -> Expr {
    both(compare(">=", x.clone(), lo), compare("<=", x, hi))
}

// The first continuation of E0, ED, F0 and F4 is restricted to avoid
// overlong encodings, surrogate code points and scalars beyond U+10FFFF.
pub(super) fn scan(
    scope: &mut Scope<'_>,
    data: &Expr,
    start: Expr,
    end: &Expr,
    limit: Option<u32>,
    code: &mut Code,
) -> Res<(Expr, Expr)> {
    let byte = |v: u8| Expr::literal(Ty::U8, v);
    let cursor = Local::new(scope, start.clone(), code);
    let valid = Local::new(scope, start, code);
    let left = Local::new(scope, num(0), code);
    let low = Local::new(scope, byte(0x80), code);
    let high = Local::new(scope, byte(0xbf), code);
    let mut step = vec![];
    let b = scope.save(arrays::item(data.clone(), cursor.get()), &mut step);
    let lead = scope.save(compare("==", left.get(), num(0)), &mut step);
    let is = |n| compare("==", b.clone(), byte(n));
    let below = |n| compare("<", b.clone(), byte(n));
    // At a scalar boundary ASCII completes immediately. There are no
    // outstanding continuation limits, and each new multibyte lead sets
    // its own limits. ASCII *inside* a sequence must take the error path
    // below and remain available to the next utf8_chunks() pull.
    let single = both(lead.clone(), below(0x80));
    let after = calc("+", cursor.get(), num(1));
    let mut fast = cursor.set(after.clone());
    fast.extend(valid.set(cursor.get()));
    fast.extend(Expr::void().code);
    let mut slow = vec![];
    let ok = scope.save(
        select(
            lead.clone(),
            between(b.clone(), byte(0xc2), byte(0xf4)),
            between(b.clone(), low.get(), high.get()),
        ),
        &mut slow,
    );
    let take = select(lead.clone(), flag(true), ok.clone());
    slow.extend(cursor.set(select(take, after, cursor.get())));
    let mut stop = Expr::void().code;
    stop.push(Step::Leave(0));
    slow.extend(ok.code);
    slow.push(Step::If(Expr::void().code, stop));
    slow.push(Step::Drop);
    let width = select(below(0xe0), num(1), select(below(0xf0), num(2), num(3)));
    slow.extend(left.set(select(lead, width, calc("-", left.get(), num(1)))));
    // Valid continuation bytes never equal a lead, so both limits also
    // reset to the full continuation interval after the first one.
    slow.extend(low.set(select(
        is(0xe0),
        byte(0xa0),
        select(is(0xf0), byte(0x90), byte(0x80)),
    )));
    slow.extend(high.set(select(
        is(0xed),
        byte(0x9f),
        select(is(0xf4), byte(0x8f), byte(0xbf)),
    )));
    slow.extend(valid.set(select(
        compare("==", left.get(), num(0)),
        cursor.get(),
        valid.get(),
    )));
    slow.extend(Expr::void().code);
    step.extend(single.code);
    step.push(Step::If(fast, slow));
    let cap = data.ty.sequence().unwrap().1;
    let guard = compare("<", cursor.get(), end.clone());
    let inner = (cap <= 64).then_some(cap).or(limit);
    code.extend(control::scoped(expr::bounded(guard.code, step, inner)?));
    code.push(Step::Drop);
    Ok((valid.get(), cursor.get()))
}

impl Scope<'_> {
    pub(super) fn text_method(
        &mut self,
        recv: Expr,
        id: &str,
        args: Args,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        match (&recv.ty, id, args.as_slice()) {
            (Ty::Utf8Chunk(n), "valid" | "invalid", []) => {
                let fields = chunk_fields(*n);
                self.project(
                    recv.array_view(fields),
                    if id == "valid" { "0" } else { "1" }.into(),
                )
            }
            (Ty::Text(n), "as_bytes", []) => {
                let ty = bytes(*n);
                Ok(recv.array_view(ty))
            }
            (Ty::Text(n), "len" | "is_empty" | "is_ascii", []) => {
                let ty = bytes(*n);
                self.array_method(recv.array_view(ty), id, args, hint)
            }
            (Ty::Text(_), "eq_ignore_ascii_case", [other]) => {
                let rhs = self.expr(other, None)?;
                self.compare_text(id, recv, owned_text::view(rhs))
            }
            (Ty::Text(_), "parse", []) => self.parse_text(recv, hint),
            (Ty::Text(_), _, _) if search::handles(id) => self.search_text(recv, id, args),
            (Ty::Text(_), _, _) => self.basic_text(recv, id, args),
            (Ty::Utf8Error, "valid_up_to", []) => {
                Ok(Expr::call(Op::Field("0".into()), vec![recv], Ty::U32))
            }
            (Ty::Utf8Error, "error_len", []) => {
                let mut code = vec![];
                let n = Expr::call(Op::Field("1".into()), vec![recv], Ty::U32);
                let n = self.save(n, &mut code);
                Ok(numbers::prefix(
                    code,
                    slices::checked(compare("!=", n.clone(), num(0)), n),
                ))
            }
            _ => Err(format!("unsupported UTF-8 method or arguments {id}")),
        }
    }
}

pub(super) fn capacity(v: &Expr) -> Res<u32> {
    match v.ty {
        Ty::Text(n) => Ok(n),
        _ => Err("expected a local str".into()),
    }
}
pub(super) fn data(v: Expr) -> Res<Expr> {
    let v = owned_text::view(v);
    let cap = capacity(&v)?;
    Ok(v.array_view(bytes(cap)))
}
pub(super) fn literal(s: &str) -> Expr {
    let data = Expr::call(Op::Data(s.as_bytes().to_vec()), vec![], Ty::Bytes);
    data.array_view(Ty::Text(s.len() as u32))
}
fn as_word(v: Expr) -> Expr {
    Expr::call(Op::IntCast, vec![v], Ty::U32)
}
pub(super) fn byte_at(data: &Expr, pos: Expr) -> Expr {
    as_word(arrays::item(data.clone(), pos))
}

pub(super) fn boundary(data: &Expr, pos: &Expr, end: &Expr) -> Expr {
    // A str cannot contain a malformed sequence. Its only interior
    // positions have the continuation byte prefix 10.
    let lead = compare(
        ">=",
        calc("wrapping_sub", byte_at(data, pos.clone()), num(128)),
        num(64),
    );
    select(
        compare("<", pos.clone(), end.clone()),
        lead,
        compare("==", pos.clone(), end.clone()),
    )
}

pub(super) fn text_range(data: &Expr, lo: Expr, hi: Expr) -> Expr {
    let cap = data.ty.sequence().unwrap().1;
    slices::segment(data, lo, hi).array_view(Ty::Text(cap))
}

impl Scope<'_> {
    // Scan once. Callers pack the borrowed or owning Result directly.
    // The text and error expressions must only run in their own arm,
    // because a valid input has no byte at the error offset.
    pub(super) fn utf8_parts(&mut self, value: Expr, code: &mut Code) -> Res<(Expr, Expr, Expr)> {
        let n = match value.ty {
            Ty::BytesN(n) => n,
            _ => match value.ty.sequence() {
                Some((Ty::U8, n)) => n,
                _ => return Err("str::from_utf8 expects a slice of bytes".into()),
            },
        };
        let input = self.save(value.array_view(bytes(n)), code);
        let length = self.save(arrays::len(&input), code);
        let (good, read) = scan(self, &input, num(0), &length, None, code)?;
        // A valid leading byte with insufficient continuation bytes at
        // end of input is truncated, not a malformed sequence of size 1.
        let incomplete = both(
            compare("==", read.clone(), length.clone()),
            chars::between(&byte_at(&input, good.clone()), 0xc2, 0xf4),
        );
        let bad = select(incomplete, num(0), calc("-", read, good.clone()));
        let error = Expr::call(Op::Pack(vec![]), vec![good.clone(), bad], Ty::Utf8Error);
        Ok((
            compare("==", good, length),
            input.array_view(Ty::Text(n)),
            error,
        ))
    }

    pub(super) fn utf8_result(&mut self, value: Expr, code: &mut Code) -> Res<Expr> {
        // Only an array has this exact length. A shorter borrowed window
        // can have the same capacity, including an empty mutable window.
        match value.ty.array() {
            Some((Ty::U8, 1)) => return Ok(self.one_byte_utf8(value, code)),
            Some((Ty::U8, n @ (2 | 4))) => return Ok(self.fixed_utf8(value, n, code)),
            _ => {}
        }
        let (valid, text, error) = self.utf8_parts(value, code)?;
        Ok(Self::checked_text(valid, text, error))
    }

    fn checked_text(valid: Expr, text: Expr, error: Expr) -> Expr {
        let target = Ty::LocalResult(Box::new(text.ty.clone()), Box::new(Ty::Utf8Error));
        select(
            valid,
            outcomes::wrap(text, &target),
            outcomes::absent(Some(error), &target),
        )
    }

    fn one_byte_utf8(&mut self, value: Expr, code: &mut Code) -> Expr {
        let input = self.save(value.array_view(bytes(1)), code);
        let byte = self.save(byte_at(&input, num(0)), code);
        let valid = compare("<", byte.clone(), num(128));
        // There is no complete multibyte scalar. A valid leading byte
        // lacks a continuation, all other invalid sequences have length 1.
        let first = chars::between(&byte, 0xc2, 0xf4);
        let invalid = select(first, num(0), num(1));
        let error = Expr::call(Op::Pack(vec![]), vec![num(0), invalid], Ty::Utf8Error);
        Self::checked_text(valid, input.array_view(Ty::Text(1)), error)
    }

    // Preserve the original input for the Ok arm and mutable writeback.
    // The exact integer width also sets the end of the UTF-8 field.
    // Padding at the end could turn a truncated scalar into a malformed one.
    fn fixed_utf8(&mut self, value: Expr, n: u32, code: &mut Code) -> Expr {
        let input = self.save(value.array_view(bytes(n)), code);
        let data = input.clone().array_view(Ty::BytesN(n));
        let width = if n == 2 { Ty::U16 } else { Ty::U32 };
        let word = Expr::call(Op::Bits(BitOp::DecodeLe), vec![data], width);
        let check = Expr::call(Op::Bits(BitOp::Utf8Prefix), vec![word], Ty::U32);
        let status = self.save(check, code);
        let valid = compare("==", status.clone(), num(4 * n));
        // The two-byte error statuses are 0, 1, 4 and 5. Their prefix
        // length is one exactly when the first scalar was ASCII.
        let prefix = if n == 2 {
            select(compare(">=", status.clone(), num(4)), num(1), num(0))
        } else {
            calc("/", status.clone(), num(4))
        };
        let invalid = calc("&", status, num(3));
        let error = Expr::call(Op::Pack(vec![]), vec![prefix, invalid], Ty::Utf8Error);
        Self::checked_text(valid, input.array_view(Ty::Text(n)), error)
    }

    pub(super) fn str_function(&mut self, id: &str, args: Args, hint: Option<&Ty>) -> Res<Expr> {
        match (id, args.as_slice()) {
            ("from_utf8_mut", [raw]) => self.utf8_mut(raw).map(|(v, _)| v),
            ("from_utf8", [raw]) => {
                let elem = Box::new(Ty::U8);
                let raw_expr = match borrows::strip(raw) {
                    E::Reference(r) => r.expr.as_ref(),
                    e => e,
                };
                let expected = match raw_expr {
                    E::Array(arr) => Some(Ty::Array(elem, arr.elems.len() as u32)),
                    E::Repeat(arr) => Some(Ty::Array(elem, unsigned(&arr.len)?)),
                    _ => None,
                };
                let input = self.expr(raw, expected.as_ref())?;
                let mut code = vec![];
                let value = self.utf8_result(input, &mut code)?;
                Ok(numbers::prefix(code, value))
            }
            (_, [first, rest @ ..]) => {
                let input = owned_text::view(self.expr(first, None)?);
                capacity(&input)?;
                self.method(input, id, rest.to_vec(), hint)
            }
            _ => Err(format!("unknown str function or arguments {id}")),
        }
    }

    // Compare original UTF-8 bytes. Lexicographic order is the scalar
    // order, and ASCII folding changes neither length nor multibyte data.
    pub(super) fn compare_text(&mut self, op: &str, a: Expr, b: Expr) -> Res<Expr> {
        let limit = capacity(&a)?.min(capacity(&b)?);
        // Unknown-length local strings already have a Bytes backing.
        // The host compares those lexicographically, exactly as str does.
        if limit > 64 && matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=") {
            return self.arithmetic(op, a.array_view(Ty::Bytes), b.array_view(Ty::Bytes));
        }
        let mut code = vec![];
        let a = self.save(data(a)?, &mut code);
        let b = self.save(data(b)?, &mut code);
        let an = self.save(arrays::len(&a), &mut code);
        let bn = self.save(arrays::len(&b), &mut code);
        let offset = Local::new(self, num(0), &mut code);
        let more = both(
            compare("<", offset.get(), an.clone()),
            compare("<", offset.get(), bn.clone()),
        );
        let fold = op == "eq_ignore_ascii_case";
        let mut get = |s: &Expr| -> Res<Expr> {
            let value = arrays::item(s.clone(), offset.get());
            if fold {
                self.method(value, "to_ascii_lowercase", vec![], None)
            } else {
                Ok(value)
            }
        };
        let x = get(&a)?;
        let y = get(&b)?;
        let advance = both(more.clone(), compare("==", x.clone(), y.clone()));
        let mut step = offset.set(calc("+", offset.get(), num(1)));
        step.extend(Expr::void().code);
        code.extend(expr::bounded_scan(advance.code, step, limit)?);
        code.push(Step::Drop);
        let eq = both(
            compare("==", an.clone(), bn.clone()),
            compare("==", offset.get(), an.clone()),
        );
        let result = match op {
            "==" | "eq_ignore_ascii_case" => eq,
            "!=" => select(eq, flag(false), flag(true)),
            "<" | "<=" | ">" | ">=" => select(more, compare(op, x, y), compare(op, an, bn)),
            _ => return Err(format!("invalid operation {op} for str")),
        };
        Ok(numbers::prefix(code, result))
    }

    fn basic_text(&mut self, recv: Expr, id: &str, args: Args) -> Res<Expr> {
        let mut code = vec![];
        let text = self.save(data(recv)?, &mut code);
        let len = self.save(arrays::len(&text), &mut code);
        let selected = match (id, args.as_slice()) {
            ("trim_ascii" | "trim_ascii_start" | "trim_ascii_end", []) => {
                let cap = text.ty.sequence().unwrap().1;
                self.ascii_slice(&text, id, &[], &mut code)?
                    .array_view(Ty::Text(cap))
            }
            ("get" | "get_unchecked", [E::Range(range)]) => {
                let b = self.text_bounds(&text, &len, range, &mut code)?;
                let part = text_range(&text, index(b.start), index(b.end));
                if id == "get" {
                    slices::checked(b.valid, part)
                } else {
                    slices::require(&mut code, b.valid);
                    part
                }
            }
            (
                "is_char_boundary"
                | "ceil_char_boundary"
                | "floor_char_boundary"
                | "split_at"
                | "split_at_checked",
                [i],
            ) => {
                let idx = self.expr(i, Some(&Ty::U32))?;
                let idx = self.save(idx, &mut code);
                let valid = boundary(&text, &idx, &len);
                if id == "is_char_boundary" {
                    valid
                } else if id.starts_with("split_at") {
                    let left = text_range(&text, num(0), idx.clone());
                    let right = text_range(&text, idx, len);
                    let pair = Ty::Tuple(vec![left.ty.clone(), right.ty.clone()]);
                    let halves = Expr::call(Op::Pack(vec![]), vec![left, right], pair);
                    if id == "split_at_checked" {
                        slices::checked(valid, halves)
                    } else {
                        slices::require(&mut code, valid);
                        halves
                    }
                } else {
                    self.nearest_boundary(&text, &len, idx, id.starts_with("ceil"), &mut code)
                }
            }
            _ => return Err(format!("unsupported UTF-8 method or arguments {id}")),
        };
        Ok(numbers::prefix(code, selected))
    }

    pub(super) fn text_bounds(
        &mut self,
        base: &Expr,
        len: &Expr,
        r: &syn::ExprRange,
        code: &mut Code,
    ) -> Res<slices::Bounds> {
        let mut b = self.slice_range(r, base, code)?;
        // Both implicit endpoints of a valid str are scalar boundaries,
        // including the empty string. Explicit endpoints still depend on
        // the actual range and may fall inside a multibyte scalar.
        if r.start.is_some() {
            b.valid = both(b.valid, boundary(base, &index(b.start), len));
        }
        if r.end.is_some() {
            b.valid = both(b.valid, boundary(base, &index(b.end), len));
        }
        Ok(b)
    }

    pub(super) fn nearest_boundary(
        &mut self,
        text: &Expr,
        len: &Expr,
        idx: Expr,
        forward: bool,
        code: &mut Code,
    ) -> Expr {
        let mut at = self.save(
            select(compare("<", idx.clone(), len.clone()), idx, len.clone()),
            code,
        );
        for _ in 0..3 {
            let next = calc(if forward { "+" } else { "-" }, at.clone(), num(1));
            at = self.save(select(boundary(text, &at, len), at, next), code);
        }
        at
    }
}
fn index(slot: u32) -> Expr {
    Expr::one(Ty::U32, Step::Get(slot))
}

// The caller supplies a boundary strictly before the end of a validated
// str. Each continuation byte is read only when the lead requires it.
pub(super) fn decode(
    scope: &mut Scope<'_>,
    data: &Expr,
    at: Expr,
    code: &mut Code,
) -> (Expr, Expr) {
    let at = scope.save(at, code);
    let head = scope.save(byte_at(data, at.clone()), code);
    let shorter = |n| compare("<", head.clone(), num(n));
    let n = scope.save(
        select(
            shorter(128),
            num(1),
            select(shorter(224), num(2), select(shorter(240), num(3), num(4))),
        ),
        code,
    );
    let mut multi = vec![];
    let mask = select(shorter(224), num(31), select(shorter(240), num(15), num(7)));
    let mut scalar = scope.save(calc("&", head.clone(), mask), &mut multi);
    for i in 1..4 {
        let next = byte_at(data, calc("+", at.clone(), num(i)));
        let append = calc(
            "|",
            calc("<<", scalar.clone(), num(6)),
            calc("&", next, num(63)),
        );
        let value = if i == 1 {
            append
        } else {
            select(compare(">", n.clone(), num(i)), append, scalar)
        };
        scalar = scope.save(value, &mut multi);
    }
    let scalar = scope.save(
        select(shorter(128), head, pattern::append(multi, scalar)),
        code,
    );
    (scalar.array_view(Ty::Char), calc("+", at, n))
}

impl Scope<'_> {
    pub(super) fn mutable_text(&self, slot: u32) -> Res<()> {
        if self.aliases.contains_key(&slot) || self.locals[slot as usize] == Ty::OwnedText {
            Ok(())
        } else {
            Err("modify text through &mut str from an exclusive byte slice".into())
        }
    }

    pub(super) fn utf8_mut(&mut self, raw: &E) -> Res<(Expr, views::View)> {
        if self.spec {
            return Err("a mutable str belongs in the contract body".into());
        }
        let (place, input) = self.mutable_place(raw)?;
        if !matches!(input.ty.sequence(), Some((Ty::U8, _)))
            || self.locals[place.slot as usize].sequence().is_none()
        {
            return Err("str::from_utf8_mut needs a mutable byte buffer".into());
        }
        let mut code = vec![];
        let input = self.save(input, &mut code);
        let start = place.position().ok_or("select a contiguous byte range")?;
        let lo = self.save_position(start.clone(), &mut code);
        let hi = self.save_position(calc("+", start, arrays::len(&input)), &mut code);
        let checked = self.utf8_result(input, &mut code)?;
        Ok((
            numbers::prefix(code, checked),
            views::View::Window(place.slot, lo, hi),
        ))
    }

    pub(super) fn text_window(
        &mut self,
        slot: u32,
        range: &syn::ExprRange,
        checked: bool,
    ) -> Res<(Expr, slices::Bounds)> {
        self.mutable_text(slot)?;
        let mut code = vec![];
        let input = self.save(data(self.get(slot))?, &mut code);
        let n = self.save(arrays::len(&input), &mut code);
        let bounds = self.text_bounds(&input, &n, range, &mut code)?;
        let part = text_range(&input, index(bounds.start), index(bounds.end));
        let out = if checked {
            slices::checked(bounds.valid.clone(), part)
        } else {
            slices::require(&mut code, bounds.valid.clone());
            part
        };
        Ok((numbers::prefix(code, out), bounds))
    }

    pub(super) fn text_case(&mut self, index: u32, m: &syn::ExprMethodCall) -> Res<Expr> {
        self.mutable_text(index)?;
        count(&m.method.to_string(), m.args.len(), 0)?;
        let v = self.get(index);
        let ty = v.ty.clone();
        let mut code = vec![];
        let temp = self.locals.len() as u32;
        let data = self.save(data(v)?, &mut code);
        let out = self.change_case(&data, temp, m, &mut code)?;
        code.extend(out.array_view(ty).code);
        code.push(Step::Set(index));
        Ok(numbers::prefix(code, Expr::void()))
    }
}
