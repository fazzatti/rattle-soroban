//! LinkedList has no borrowable contiguous backing and no capacity API.
//! Keep its local type private while representing its logical order with
//! persistent host objects. Only the two ends expose mutable elements.
use super::*;
use syn::ExprMethodCall as Call;

pub(in crate::soroban::frontend) fn updates(op: &str) -> bool {
    matches!(
        op,
        "push_front"
            | "push_back"
            | "push_front_mut"
            | "push_back_mut"
            | "pop_front"
            | "pop_back"
            | "append"
            | "extend"
            | "clear"
            | "split_off"
    )
}

fn list(t: &Ty) -> Ty {
    Ty::HeapList(Box::new(t.clone()))
}

impl Scope<'_> {
    pub(super) fn list_constructor(
        &mut self,
        c: &syn::ExprCall,
        p: &syn::Path,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let seg = &p.segments;
        if seg.len() != 4 || !seg[3].arguments.is_none() {
            return Err("expected a LinkedList constructor".into());
        }
        let explicit = self.heap_type(&seg[2].arguments)?;
        let t = explicit.as_ref().or(match hint {
            Some(Ty::HeapList(t)) => Some(t.as_ref()),
            _ => None,
        });
        let args = c.args.iter().collect::<Args>();
        let data = match (seg[3].ident.to_string().as_str(), args.as_slice()) {
            ("new" | "default", []) => empty(t.unwrap_or(&Ty::Void)),
            ("from", [input]) => {
                let input = borrows::strip(input);
                if matches!(input, E::Array(_) | E::Repeat(_)) {
                    self.heap_from(input, t)?
                } else {
                    let data = self.expr(input, None)?;
                    let (elem, _) = data
                        .ty
                        .array()
                        .ok_or("construct a LinkedList from a fixed array")?;
                    if t.is_some_and(|expected| expected != elem) {
                        return Err("wrong LinkedList element type".into());
                    }
                    data
                }
            }
            _ => return Err("unsupported LinkedList constructor".into()),
        };
        let target = list(data.ty.sequence().unwrap().0);
        Ok(data.array_view(target))
    }

    pub(super) fn list_push(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &Call,
        borrow: bool,
    ) -> Res<(Expr, Expr)> {
        let op = m.method.to_string();
        count(&op, m.args.len(), 1)?;
        let base = self.get(slot);
        if self.undecided(&m.receiver) {
            let input = self.expr(&m.args[0], None)?;
            self.inference.constrain(&base, &list(&input.ty));
            return Err("give the LinkedList an element type".into());
        }
        let mut code = vec![];
        let input = self.expr(&m.args[0], Some(t))?;
        let value = self.save(input, &mut code);
        let (pos, next) = if op.starts_with("push_front") {
            let (prefix, repr) = storage(&base);
            let next = host_expr(
                &format!("{prefix}_insert"),
                vec![view(base.clone()), num(0), word(value.clone())],
                repr,
            );
            (num(0), next.array_view(base.ty))
        } else {
            (calc("-", len(&base), num(1)), pushed(base, value.clone()))
        };
        assign(&mut code, slot, next);
        let value = if borrow {
            self.write_back(slot, &mut code);
            value
        } else {
            Expr::void()
        };
        Ok((pos, append(code, value)))
    }

    pub(in crate::soroban::frontend) fn list_update(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &Call,
    ) -> Res<Expr> {
        let mut code = vec![];
        let base = self.get(slot);
        let op = m.method.to_string();
        count(
            &op,
            m.args.len(),
            usize::from(!matches!(op.as_str(), "pop_front" | "pop_back" | "clear")),
        )?;
        let mut result = Expr::void();
        let next = match op.as_str() {
            "push_front" | "push_back" | "push_front_mut" | "push_back_mut" => {
                return Ok(self.list_push(slot, t, m, op.ends_with("_mut"))?.1);
            }
            "pop_front" | "pop_back" => {
                let n = self.save(len(&base), &mut code);
                let any = compare(">", n.clone(), num(0));
                let (pos, lo, hi) = if op == "pop_front" {
                    (num(0), num(1), n)
                } else {
                    let last = calc("-", n, num(1));
                    (last.clone(), num(0), last)
                };
                result = self.save(
                    slices::checked(any.clone(), item(base.clone(), pos)),
                    &mut code,
                );
                let remaining = raw(&base, lo, hi).array_view(base.ty.clone());
                select(any, remaining, base)
            }
            "append" => {
                let (other, source) = self.mutable_place(&m.args[0])?;
                if other.slot == slot {
                    return Err("append needs distinct LinkedList owners".into());
                }
                self.inference.constrain(&base, &source.ty);
                self.inference.constrain(&source, &base.ty);
                let source = self.save(source.expect(&base.ty)?, &mut code);
                other.store(self, empty(t).array_view(base.ty.clone()), &mut code);
                let (prefix, repr) = storage(&base);
                host_expr(
                    &format!("{prefix}_append"),
                    vec![view(base.clone()), view(source)],
                    repr,
                )
                .array_view(base.ty)
            }
            "extend" => {
                return self.extend_heap(slot, &m.args[0], expr::loop_bound(&m.attrs)?, true)
            }
            "split_off" => {
                return Ok(self
                    .heap_update(slot, t, base, m)?
                    .expect("checked LinkedList::split_off"))
            }
            _ => empty(t).array_view(base.ty),
        };
        assign(&mut code, slot, next);
        Ok(append(code, result))
    }

    pub(super) fn extract_list(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &Call,
        collect: Option<(&Call, Option<&Ty>)>,
    ) -> Res<Expr> {
        self.writable(&m.receiver)?;
        let Some((terminal, hint)) = collect else {
            return self.keep_elements(slot, t, m, None, None);
        };
        count("collect", terminal.args.len(), 0)?;
        let params = terminal
            .turbofish
            .as_ref()
            .map(|g| g.args.iter().collect::<Vec<_>>())
            .unwrap_or_default();
        let target = self.collect_sequence(&params, hint, t)?;
        let limit = expr::loop_bound(&terminal.attrs)?;
        let mut code = vec![];
        let dest = self.save_position(empty(t).array_view(target), &mut code);
        code.extend(self.keep_elements(slot, t, m, Some(dest), limit)?.code);
        code.push(Step::Drop);
        self.write_back(slot, &mut code);
        Ok(append(code, self.get(dest)))
    }
}
