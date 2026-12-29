//! alloc::collections::BinaryHeap. The internal vector is observable via
//! iter, drain and into_vec, so each mutation preserves Rust's heap order.
mod batch;
mod guard;
pub(in crate::soroban::frontend) use guard::Guard;
mod sift;
use super::*;
use syn::ExprMethodCall as Call;

fn priority(t: &Ty) -> Ty {
    Ty::BinaryHeap(Box::new(t.clone()))
}
fn flag(v: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(v))
}

pub(in crate::soroban::frontend) fn updates(op: &str) -> bool {
    matches!(
        op,
        "push"
            | "pop"
            | "append"
            | "extend"
            | "retain"
            | "clear"
            | "reserve"
            | "reserve_exact"
            | "try_reserve"
            | "try_reserve_exact"
            | "shrink_to"
            | "shrink_to_fit"
    )
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn priority_slot(&self, source: &E) -> Option<u32> {
        let slot = self.names.get(&path(borrows::strip(source)).ok()?)?.0;
        matches!(self.locals[slot as usize], Ty::BinaryHeap(_)).then_some(slot)
    }

    pub(super) fn priority_input(&self, input: &E) -> bool {
        match borrows::strip(input) {
            E::Call(c) => matches!(&*c.func, E::Path(p) if types::alloc_heap(&p.path)),
            E::MethodCall(m) if m.method == "clone" => self.priority_input(&m.receiver),
            E::MethodCall(m) if m.method == "collect" => {
                matches!(
                    m.turbofish.as_ref().and_then(|t| t.args.first()),
                    Some(GenericArgument::Type(syn::Type::Path(p))) if types::alloc_heap(&p.path)
                )
            }
            root => self.priority_slot(root).is_some(),
        }
    }

    fn priority_len(&mut self, slot: u32, limit: Option<u32>, code: &mut Code) -> Expr {
        let n = self.save(len(&self.get(slot)), code);
        if let Some(max) = limit {
            require(code, compare("<=", n.clone(), num(max)));
        }
        n
    }

    pub(super) fn priority_constructor(
        &mut self,
        c: &syn::ExprCall,
        p: &syn::Path,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let seg = &p.segments;
        if seg.len() != 4 || !seg[3].arguments.is_none() {
            return Err("expected a BinaryHeap constructor".into());
        }
        let explicit = self.heap_type(&seg[2].arguments)?;
        let t = explicit.as_ref().or(match hint {
            Some(Ty::BinaryHeap(t)) => Some(t.as_ref()),
            _ => None,
        });
        let name = seg[3].ident.to_string();
        let args = c.args.iter().collect::<Args>();
        match (name.as_str(), args.as_slice()) {
            ("new" | "default", []) => {
                let elem = t.unwrap_or(&Ty::Void);
                Ok(empty(elem).array_view(priority(elem)))
            }
            ("with_capacity", [n]) => {
                let elem = t.unwrap_or(&Ty::Void);
                Ok(self.with_capacity(elem, n)?.array_view(priority(elem)))
            }
            ("from", [input]) => {
                let source = borrows::strip(input);
                let mut bound = expr::loop_bound(&c.attrs)?;
                if self.reference_depth(source) > 0 {
                    return Err("construct a BinaryHeap from an owned array or Vec".into());
                }
                let n = match source {
                    E::Array(a) => Some(a.elems.len() as u32),
                    E::Repeat(r) => Some(unsigned(&r.len)?),
                    _ => None,
                };
                let data = if let Some(n) = n {
                    bound = bound.or((n <= 64).then_some(n));
                    self.heap_from(source, t)?
                } else {
                    let data = self.expr(source, None)?;
                    match &data.ty {
                        Ty::Array(_, n) => bound = bound.or((*n <= 64).then_some(*n)),
                        Ty::HeapVec(_) => {
                            if let Some(&(slot, _)) =
                                path(source).ok().as_ref().and_then(|s| self.names.get(s))
                            {
                                self.consume_allocation(slot)?;
                            }
                        }
                        _ => return Err("construct a BinaryHeap from an array or owned Vec".into()),
                    }
                    data
                };
                let elem = data.ty.sequence().unwrap().0;
                if t.is_some_and(|expected| expected != elem) {
                    return Err("wrong BinaryHeap element type".into());
                }
                let ty = priority(elem);
                self.build_priority(data.array_view(ty), bound)
            }
            _ => Err(format!("unsupported BinaryHeap constructor {name}")),
        }
    }

    pub(in crate::soroban::frontend) fn build_priority(
        &mut self,
        data: Expr,
        limit: Option<u32>,
    ) -> Res<Expr> {
        order::comparable(data.ty.sequence_storage().unwrap().0)?;
        let mut code = vec![];
        let slot = self.save_position(data, &mut code);
        let n = self.priority_len(slot, limit, &mut code);
        self.heapify(slot, n, limit, &mut code)?;
        Ok(append(code, self.get(slot)))
    }

    pub(in crate::soroban::frontend) fn priority_update(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &Call,
    ) -> Res<Expr> {
        let op = m.method.to_string();
        let base = self.get(slot);
        let mut code = vec![];
        match op.as_str() {
            "push" => {
                count(&op, m.args.len(), 1)?;
                if self.undecided(&m.receiver) {
                    let input = self.expr(&m.args[0], None)?;
                    self.inference.constrain(&base, &priority(&input.ty));
                    return Err("give the BinaryHeap an element type".into());
                }
                order::comparable(t)?;
                let x = self.expr(&m.args[0], Some(t))?;
                let value = self.save(x, &mut code);
                let n = self.save(len(&base), &mut code);
                self.grow_to_length(slot, Some(calc("+", n.clone(), num(1))), &mut code)?;
                assign(&mut code, slot, pushed(base, value.clone()));
                self.sift_up(slot, n, value, None, &mut code)?;
            }
            "pop" => {
                count(&op, m.args.len(), 0)?;
                order::comparable(t)?;
                let n = self.save(len(&base), &mut code);
                let mut body = vec![];
                let root = self.save(item(base.clone(), num(0)), &mut body);
                self.pop_root(slot, n.clone(), &mut body)?;
                let ty = t.clone().optional();
                let answer = append(body, outcomes::wrap(root, &ty));
                let none = outcomes::absent(None, &ty);
                return Ok(append(code, select(compare(">", n, num(0)), answer, none)));
            }
            "append" | "retain" | "extend" => return self.priority_batch(slot, t, m),
            "clear" => {
                count(&op, m.args.len(), 0)?;
                assign(&mut code, slot, empty(t).array_view(base.ty));
            }
            _ => return self.manage_capacity(slot, t, m),
        }
        Ok(append(code, Expr::void()))
    }

    fn pop_root(&mut self, slot: u32, n: Expr, code: &mut Code) -> Res<()> {
        let base = self.get(slot);
        let last = self.save(calc("-", n, num(1)), code);
        let hole = self.save(item(base.clone(), last.clone()), code);
        assign(
            code,
            slot,
            raw(&base, num(0), last.clone()).array_view(base.ty),
        );
        let mut repair = vec![];
        self.sift_down(slot, num(0), last.clone(), hole, None, &mut repair)?;
        code.extend(
            select(
                compare(">", last, num(0)),
                append(repair, Expr::void()),
                Expr::void(),
            )
            .code,
        );
        code.push(Step::Drop);
        Ok(())
    }

    pub(super) fn priority_terminal(&mut self, m: &Call) -> Res<Option<Expr>> {
        if !matches!(
            m.method.to_string().as_str(),
            "into_vec" | "into_sorted_vec"
        ) || m.turbofish.is_some()
        {
            return Ok(None);
        }
        if !self.priority_input(&m.receiver) {
            return Ok(None);
        }
        count(&m.method.to_string(), m.args.len(), 0)?;
        let mut code = vec![];
        let owner = if let Some(owner) = self.priority_slot(&m.receiver) {
            self.consume_allocation(owner)?;
            owner
        } else {
            let value = self.expr(&m.receiver, None)?;
            self.save_position(value, &mut code)
        };
        let base = self.get(owner);
        let t = base.ty.sequence_storage().unwrap().0;
        if m.method == "into_sorted_vec" {
            order::comparable(t)?;
            let limit = expr::loop_bound(&m.attrs)?;
            let n = self.priority_len(owner, limit, &mut code);
            self.order_heap(owner, n, limit, &mut code)?;
        }
        let out = ty(t);
        Ok(Some(append(code, base.array_view(out))))
    }

    pub(in crate::soroban::frontend) fn drain_priority(
        &mut self,
        slot: u32,
        m: &Call,
    ) -> Res<Expr> {
        count("drain", m.args.len(), 0)?;
        self.writable(&m.receiver)?;
        let base = self.get(slot);
        let t = base.ty.sequence_storage().unwrap().0;
        let mut code = vec![];
        let data = self.save(base.clone().array_view(ty(t)), &mut code);
        assign(&mut code, slot, empty(t).array_view(base.ty));
        self.write_back(slot, &mut code);
        Ok(append(code, data))
    }
}
