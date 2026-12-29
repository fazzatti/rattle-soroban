//! Constructors operate on the exact code units. A failed from_utf8
//! retains both the original allocation and its validation error.
use super::*;
use iterators::Local;

fn bool_val(b: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(b))
}
fn bound(v: &Expr) -> Option<u32> {
    let cap = v.ty.sequence().unwrap().1;
    (cap <= 64).then_some(cap)
}

impl Scope<'_> {
    pub(super) fn string_decode(
        &mut self,
        source: &E,
        utf8: bool,
        lossy: bool,
        limit: Option<u32>,
    ) -> Res<Expr> {
        let word = if utf8 { Ty::U8 } else { Ty::U16 };
        let mut code = vec![];
        if utf8 && !lossy {
            let ty = heap::ty(&word);
            let input = self.expr(source, Some(&ty))?;
            self.consume_text(source)?;
            // A literal vector is represented by its backing fixed array.
            // Preserve that bound for the UTF-8 proof before saving it.
            let bound = match input.code.as_slice() {
                [Step::Call(Call {
                    op: Op::Host(id), ..
                }), Step::Call(_)]
                    if id == "bytes_new" =>
                {
                    Some(0)
                }
                [.., Step::Call(c)] if c.op == Op::Representation => {
                    c.args[0].sequence().map(|(_, n)| n)
                }
                _ => None,
            };
            let data = self.save(input, &mut code);
            if let Some(max) = limit {
                require(&mut code, compare("<=", arrays::len(&data), num(max)));
            }
            let slice = data.clone().array_view(Ty::Slice(
                Box::new(word),
                limit.or(bound).unwrap_or(u32::MAX),
            ));
            let (valid, _, why) = self.utf8_parts(slice, &mut code)?;
            let target = Ty::LocalResult(Box::new(Ty::OwnedText), Box::new(Ty::FromUtf8Error));
            let err = Expr::call(Op::Pack(vec![]), vec![data.clone(), why], Ty::FromUtf8Error);
            let value = select(
                valid,
                outcomes::wrap(owned(data), &target),
                outcomes::absent(Some(err), &target),
            );
            return Ok(prefix(code, value));
        }
        let raw = match borrows::strip(source) {
            E::Reference(r) => r.expr.as_ref(),
            e => e,
        };
        let hint = match raw {
            E::Array(a) => Some(Ty::Array(Box::new(word.clone()), a.elems.len() as u32)),
            E::Repeat(r) => Some(Ty::Array(Box::new(word.clone()), unsigned(&r.len)?)),
            _ => None,
        };
        let input = self.expr(source, hint.as_ref())?;
        if !matches!(input.ty.sequence(), Some((t,_)) if t==&word) {
            return Err(format!("expected a slice of {word:?} code units"));
        }
        let mut data = self.save(input, &mut code);
        let n = self.save(arrays::len(&data), &mut code);
        if let Some(max) = limit {
            require(&mut code, compare("<=", n.clone(), num(max)));
            data = data.array_view(Ty::Slice(Box::new(word), max));
        }
        let cursor = Local::new(self, num(0), &mut code);
        let result = Local::new(self, owned(heap::empty(&Ty::U8)), &mut code);
        let mut step = vec![];
        let mut guard = compare("<", cursor.get(), n.clone());
        let value = if utf8 {
            let (valid, end) = text::scan(self, &data, cursor.get(), &n, None, &mut step)?;
            let before = slices::raw(&data, cursor.get(), valid.clone());
            let replacement = owned(text::literal("�"));
            let part = select(
                compare("==", valid.clone(), end.clone()),
                owned(before.clone()),
                join(before, replacement),
            );
            step.extend(result.set(join(result.get(), part)));
            step.extend(cursor.set(end));
            result.get().array_view(Ty::CowText)
        } else {
            let x = arrays::item(data.clone(), cursor.get()).array_view(Ty::U32);
            let x = self.save(x, &mut step);
            let next = self.save(calc("+", cursor.get(), num(1)), &mut step);
            let y = arrays::item(data.clone(), next.clone()).array_view(Ty::U32);
            let y = self.save(select(compare("<", next.clone(), n), y, num(0)), &mut step);
            let paired = self.save(
                select(
                    chars::between(&x, 0xd800, 0xdbff),
                    chars::between(&y, 0xdc00, 0xdfff),
                    bool_val(false),
                ),
                &mut step,
            );
            let high = calc("<<", calc("&", x.clone(), num(1023)), num(10));
            let pair = calc("+", num(0x10000), calc("|", high, calc("&", y, num(1023))));
            let invalid = self.save(
                select(
                    paired.clone(),
                    bool_val(false),
                    chars::between(&x, 0xd800, 0xdfff),
                ),
                &mut step,
            );
            let scalar = select(
                paired.clone(),
                pair,
                select(invalid.clone(), num(0xfffd), x),
            );
            let text = self.scalar_string(scalar.array_view(Ty::Char), &mut step);
            step.extend(result.set(join(result.get(), text)));
            step.extend(cursor.set(select(paired, calc("+", next.clone(), num(1)), next)));
            if lossy {
                result.get()
            } else {
                let valid = Local::new(self, bool_val(true), &mut code);
                step.extend(valid.set(compare("==", invalid, bool_val(false))));
                guard = select(valid.get(), guard, bool_val(false));
                let t = Ty::LocalResult(Box::new(Ty::OwnedText), Box::new(Ty::FromUtf16Error));
                select(
                    valid.get(),
                    outcomes::wrap(result.get(), &t),
                    outcomes::absent(Some(Expr::void().array_view(Ty::FromUtf16Error)), &t),
                )
            }
        };
        step.extend(Expr::void().code);
        let body = expr::bounded(guard.code, step, bound(&data))?;
        code.extend(control::scoped(body));
        code.push(Step::Drop);
        Ok(prefix(code, value))
    }
}
