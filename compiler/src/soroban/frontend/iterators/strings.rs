//! UTF-8 views retain byte positions. Reversing a character traversal
//! walks back to the nearest lead, rather than reversing the byte string.
use super::*;
use character::Escape;
use slices::{calc, compare, num};

pub(super) fn source(m: &MethodCall) -> bool {
    m.args.is_empty()
        && matches!(
            m.method.to_string().as_str(),
            "chars" | "char_indices" | "bytes" | "encode_utf16"
        )
}

fn ceil_div(n: &Expr, d: u32) -> Expr {
    let rem = calc("%", n.clone(), num(d));
    let round = select(compare("==", rem, num(0)), num(0), num(1));
    calc("+", calc("/", n.clone(), num(d)), round)
}

impl Traversal {
    pub(super) fn text(
        scope: &mut Scope<'_>,
        m: &MethodCall,
        value: Expr,
        limit: Option<u32>,
        reverse: bool,
    ) -> Res<Self> {
        let id = m.method.to_string();
        if m.turbofish.is_some() || !m.args.is_empty() {
            return Err(format!("{id} expects no type arguments or input"));
        }
        let cap = text::capacity(&value)?;
        let mut init = vec![];
        let input = scope.save(text::data(value)?, &mut init);
        let len = scope.save(arrays::len(&input), &mut init);
        let at = Local::new(scope, if reverse { len.clone() } else { num(0) }, &mut init);
        let test = if reverse {
            compare(">", at.get(), num(0))
        } else {
            compare("<", at.get(), len.clone())
        };
        let mut body = vec![];
        let mut advance = vec![];
        let (item, sz, max) = if id == "bytes" {
            let index = if reverse {
                calc("-", at.get(), num(1))
            } else {
                at.get()
            };
            advance.extend(at.change(if reverse { "-" } else { "+" }));
            (arrays::item(input, index), Size::Exact(len), cap)
        } else {
            let start = if reverse {
                scope.nearest_boundary(&input, &len, calc("-", at.get(), num(1)), false, &mut body)
            } else {
                at.get()
            };
            let (ch, next) = text::decode(scope, &input, start.clone(), &mut body);
            if id == "chars" || id == "char_indices" {
                advance.extend(at.set(if reverse { start.clone() } else { next }));
                let item = if id == "chars" {
                    ch
                } else {
                    Expr::call(
                        Op::Pack(vec![]),
                        vec![start, ch],
                        Ty::Tuple(vec![Ty::U32, Ty::Char]),
                    )
                };
                (item, Size::Between(ceil_div(&len, 4), len), cap)
            } else {
                if reverse {
                    return Err(format!("str::{id} is a forward iterator"));
                }
                let x = scope.save(ch.array_view(Ty::U32), &mut body);
                let offset = Local::new(scope, num(0), &mut init);
                let (v, width, sz, max) = if id == "encode_utf16" {
                    let v = select(
                        compare("==", offset.get(), num(0)),
                        chars::utf16(&x, false),
                        chars::utf16(&x, true),
                    );
                    (
                        v,
                        chars::wide(&x),
                        Size::Between(ceil_div(&len, 3), len),
                        cap,
                    )
                } else {
                    let escape = Escape::new(
                        scope,
                        &x,
                        &id,
                        Some(compare("==", start, num(0))),
                        &mut body,
                    );
                    let width = escape.length.clone();
                    (
                        escape.at(scope, offset.get(), &mut body),
                        width,
                        Size::Flatten(Box::new(Size::Exact(len)), None),
                        cap.saturating_mul(10),
                    )
                };
                let inc = calc("+", offset.get(), num(1));
                let last = scope.save(compare("==", inc.clone(), width), &mut body);
                advance.extend(at.set(select(last.clone(), next, at.get())));
                advance.extend(offset.set(select(last, num(0), inc)));
                (v, sz, max)
            }
        };
        Ok(Self {
            init,
            test,
            body,
            advance,
            size: Some(sz),
            limit: limit.or_else(|| (max <= 64).then_some(max)),
            item: Some(item),
            place: None,
            depth: 0,
        })
    }
}

impl Scope<'_> {
    // Seek through escape lengths. A ten-character escape still uses
    // one input step. For last, decode just the final scalar.
    pub(super) fn text_escape(&mut self, v: Expr, kind: &str, end: &MethodCall) -> Res<Expr> {
        let cap = text::capacity(&v)?;
        let mut init = vec![];
        let data = self.save(text::data(v)?, &mut init);
        let len = self.save(arrays::len(&data), &mut init);
        let last = end.method == "last";
        let at = Local::new(self, num(0), &mut init);
        let test = compare("<", at.get(), len.clone());
        let mut body = vec![];
        let start = if last {
            self.nearest_boundary(
                &data,
                &len,
                calc("-", len.clone(), num(1)),
                false,
                &mut body,
            )
        } else {
            at.get()
        };
        let (ch, next) = text::decode(self, &data, start.clone(), &mut body);
        let x = self.save(ch.array_view(Ty::U32), &mut body);
        let escape = Escape::new(
            self,
            &x,
            kind,
            Some(compare("==", start, num(0))),
            &mut body,
        );
        let width = escape.length.clone();
        let out = if end.method == "count" {
            let total = Local::new(self, num(0), &mut init);
            body.extend(total.set(calc("+", total.get(), width)));
            total
        } else {
            let skip = if let Some(arg) = end.args.first() {
                self.expr(arg, Some(&Ty::U32))?
            } else {
                num(0)
            };
            let skip = Local::new(self, skip, &mut init);
            let i = if last {
                calc("-", width.clone(), num(1))
            } else {
                skip.get()
            };
            let value = Local::new(self, terminal::none(&Ty::Char, self.defs)?, &mut init);
            let mut hit = vec![];
            let selected = escape.at(self, i, &mut hit);
            hit.extend(value.set(terminal::some(selected)));
            hit.extend(Expr::void().code);
            hit.push(Step::Leave(0));
            body.extend(compare("<", skip.get(), width.clone()).code);
            body.push(Step::If(hit, Expr::void().code));
            body.push(Step::Drop);
            body.extend(skip.set(calc("-", skip.get(), width)));
            value
        };
        body.extend(at.set(next));
        body.extend(Expr::void().code);
        let bound = if last || end.method == "next" {
            Some(1)
        } else {
            (cap <= 64).then_some(cap)
        };
        init.extend(scoped(bounded(test.code, body, bound)?));
        init.push(Step::Drop);
        Ok(pattern::append(init, out.get()))
    }
}

impl Scope<'_> {
    // Seek by counting lead bytes instead of reconstructing every
    // skipped scalar. Each valid lead contributes one scalar and
    // either one or two UTF-16 units. Continuations contribute zero.
    pub(super) fn seek_text(&mut self, p: &Pipeline<'_>, m: &MethodCall) -> Res<Option<Expr>> {
        let E::MethodCall(start) = p.source else {
            return Ok(None);
        };
        if !source(start)
            || start.turbofish.is_some()
            || !m.attrs.is_empty()
            || m.turbofish.is_some()
            || !matches!(m.method.to_string().as_str(), "nth" | "nth_back")
            || !p
                .adapters
                .iter()
                .all(|a| a.method == "rev" && a.turbofish.is_none() && a.args.is_empty())
        {
            return Ok(None);
        }
        let kind = start.method.to_string();
        let wide = kind == "encode_utf16";
        if wide && (m.method == "nth_back" || !p.adapters.is_empty()) {
            return Err("str::encode_utf16 is a forward iterator".into());
        }
        count("text iterator index", m.args.len(), 1)?;
        let reverse = (m.method == "nth_back") ^ !p.adapters.len().is_multiple_of(2);
        let mut init = vec![];
        let text = self.expr(&start.receiver, None)?;
        let cap = text::capacity(&text)?;
        let input = self.save(text::data(text)?, &mut init);
        let len = self.save(arrays::len(&input), &mut init);
        let skip = self.expr(&m.args[0], Some(&Ty::U32))?;
        let skip = Local::new(self, skip, &mut init);
        let offset = |n: Expr| {
            if reverse {
                calc("-", calc("-", len.clone(), num(1)), n)
            } else {
                n
            }
        };
        if kind == "bytes" {
            let b = arrays::item(input, offset(skip.get()));
            let value = slices::checked(compare("<", skip.get(), len.clone()), b);
            return Ok(Some(pattern::append(init, value)));
        }
        let first = select(compare("<", skip.get(), len.clone()), num(0), len.clone());
        let cursor = Local::new(self, first, &mut init);
        let mut body = vec![];
        let pos = self.save(offset(cursor.get()), &mut body);
        let head = self.save(text::byte_at(&input, pos.clone()), &mut body);
        let width = if wide {
            select(compare(">=", head.clone(), num(240)), num(2), num(1))
        } else {
            num(1)
        };
        let cont = compare("<", calc("wrapping_sub", head, num(128)), num(64));
        let width = self.save(select(cont, num(0), width), &mut body);
        let mut success = vec![];
        success.extend(Expr::void().code);
        success.push(Step::Leave(0));
        body.extend(compare("<", skip.get(), width.clone()).code);
        body.push(Step::If(success, Expr::void().code));
        body.push(Step::Drop);
        body.extend(skip.set(calc("-", skip.get(), width)));
        body.extend(cursor.change("+"));
        body.extend(Expr::void().code);
        let test = compare("<", cursor.get(), len.clone());
        init.extend(scoped(expr::bounded_scan(test.code, body, cap)?));
        init.push(Step::Drop);
        // On a hit, the cursor still points at the selected lead.
        // Decode outside the unrolled scan so the whole decoder
        // occurs just once regardless of the declared input bound.
        let mut success = vec![];
        let pos = self.save(offset(cursor.get()), &mut success);
        let (ch, _) = text::decode(self, &input, pos.clone(), &mut success);
        let selected = match kind.as_str() {
            "char_indices" => Expr::call(
                Op::Pack(vec![]),
                vec![pos, ch],
                Ty::Tuple(vec![Ty::U32, Ty::Char]),
            ),
            "encode_utf16" => {
                let x = ch.array_view(Ty::U32);
                select(
                    compare("==", skip.get(), num(0)),
                    chars::utf16(&x, false),
                    chars::utf16(&x, true),
                )
            }
            _ => ch,
        };
        let valid = compare("<", cursor.get(), len);
        let out = slices::checked(valid, pattern::append(success, selected));
        Ok(Some(pattern::append(init, out)))
    }
}
