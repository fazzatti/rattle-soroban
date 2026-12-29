//! All changing operations preserve UTF-8. Positions are byte offsets.
//! Test boundaries before slicing and capture removal results before
//! replacing their source. Capacity is tracked separately from length.
use super::*;

fn part(data: &Expr, lo: Expr, hi: Expr) -> Expr {
    owned(slices::raw(data, lo, hi))
}

impl Scope<'_> {
    fn text_index(&mut self, raw: &E, code: &mut Code) -> Res<Expr> {
        let value = self.expr(raw, Some(&Ty::U32))?;
        Ok(self.save(value, code))
    }

    fn pop_text(&mut self, slot: u32, base: &Expr, n: Expr) -> Expr {
        let mut body = vec![];
        let mut pos = self.save(calc("-", n.clone(), num(1)), &mut body);
        // A scalar contains at most three continuation bytes.
        for _ in 0..3 {
            let b = text::byte_at(base, pos.clone());
            let tail = chars::between(&b, 0x80, 0xbf);
            let prev = calc("-", pos.clone(), num(1));
            pos = self.save(select(tail, prev, pos), &mut body);
        }
        let (c, _) = text::decode(self, base, pos.clone(), &mut body);
        let c = self.save(c, &mut body);
        assign(&mut body, slot, part(base, num(0), pos));
        slices::checked(compare("!=", n, num(0)), prefix(body, c))
    }

    pub(in super::super) fn update_text(
        &mut self,
        slot: u32,
        m: &syn::ExprMethodCall,
    ) -> Res<Expr> {
        let method = m.method.to_string();
        let id = method.as_str();
        let args = m.args.iter().collect::<Args>();
        let mut code = vec![];
        let mut result = Expr::void();
        let recv = self.get(slot);
        let data = slice(recv.clone())?;
        let n = arrays::len(&data);
        let next = match (id, args.as_slice()) {
            (
                "reserve" | "reserve_exact" | "try_reserve" | "try_reserve_exact" | "shrink_to"
                | "shrink_to_fit",
                _,
            ) => return self.manage_capacity(slot, &Ty::U8, m),
            ("make_ascii_uppercase" | "make_ascii_lowercase", _) => return self.text_case(slot, m),
            ("clear", []) => owned(heap::empty(&Ty::U8)),
            ("retain", [predicate]) => {
                return self.retain_text(slot, predicate, expr::loop_bound(&m.attrs)?)
            }
            ("pop", []) => return Ok(self.pop_text(slot, &data, n)),
            ("push_str", [e]) => join(recv, self.string_rhs(e)?),
            ("push", [e]) => {
                let c = self.expr(e, Some(&Ty::Char))?;
                let bytes = self.scalar_string(c, &mut code);
                join(recv, bytes)
            }
            ("insert" | "insert_str", [at, e]) => {
                let at = self.text_index(at, &mut code)?;
                let v = if id == "insert" {
                    let c = self.expr(e, Some(&Ty::Char))?;
                    self.scalar_string(c, &mut code)
                } else {
                    self.string_rhs(e)?
                };
                let bytes = self.save(slice(v)?, &mut code);
                require(&mut code, text::boundary(&data, &at, &n));
                owned(self.replace_slice(&data, at.clone(), at, bytes))
            }
            ("remove", [at]) => {
                let at = self.text_index(at, &mut code)?;
                require(&mut code, compare("<", at.clone(), n.clone()));
                require(&mut code, text::boundary(&data, &at, &n));
                let (c, end) = text::decode(self, &data, at.clone(), &mut code);
                result = self.save(c, &mut code);
                owned(self.replace_slice(&data, at, end, heap::empty(&Ty::U8)))
            }
            ("split_off" | "truncate", [at]) => {
                let at = self.text_index(at, &mut code)?;
                let at = if id == "truncate" {
                    self.save(self.arithmetic("min", at, n.clone())?, &mut code)
                } else {
                    at
                };
                require(&mut code, text::boundary(&data, &at, &n));
                if id == "split_off" {
                    result = self.save(part(&data, at.clone(), n), &mut code);
                }
                part(&data, num(0), at)
            }
            ("extend_from_within", [E::Range(range)]) => {
                let b = self.text_bounds(&data, &n, range, &mut code)?;
                require(&mut code, b.valid);
                join(recv, part(&data, self.get(b.start), self.get(b.end)))
            }
            ("replace_range", [E::Range(range), replacement]) => {
                let b = self.text_bounds(&data, &n, range, &mut code)?;
                let replacement = self.string_rhs(replacement)?;
                let bytes = self.save(slice(replacement)?, &mut code);
                require(&mut code, b.valid);
                owned(self.replace_slice(&data, self.get(b.start), self.get(b.end), bytes))
            }
            _ => return Err(format!("unsupported String mutation or arguments {id}")),
        };
        assign(&mut code, slot, next);
        if matches!(
            id,
            "insert" | "insert_str" | "push" | "push_str" | "extend_from_within" | "replace_range"
        ) {
            self.grow_capacity(slot, &mut code)?;
        }
        Ok(prefix(code, result))
    }
}
