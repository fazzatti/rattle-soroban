//! Disjoint slice borrows. Evaluate all arguments once, then check the
//! bounds and earlier overlaps of each index in source order. Project a
//! borrowed element or window only on the success branch.
use super::*;
use syn::Pat;
use views::View;

pub(in super::super) fn error(key: &str) -> Option<Expr> {
    Some(Expr::literal(
        Ty::DisjointError,
        match key {
            "GetDisjointMutError::IndexOutOfBounds" => 0,
            "GetDisjointMutError::OverlappingIndices" => 1,
            _ => return None,
        },
    ))
}

// A contiguous run of index locals, or (start, exclusive end) pairs.
// No address escapes the call. All aliases retain the original owner.
#[derive(Clone, Copy)]
pub(in super::super) struct Parts {
    pub(in super::super) owner: u32,
    first: u32,
    n: u32,
    ranges: bool,
}
impl Parts {
    fn view(self, i: u32) -> View {
        if self.ranges {
            let lo = self.first + 2 * i;
            View::Window(self.owner, lo, lo + 1)
        } else {
            View::Item(self.owner, self.first + i)
        }
    }
    fn names(self, pattern: &Pat) -> Res<Vec<(u32, &syn::Ident, View)>> {
        let Pat::Slice(items) = pattern else {
            return Err("destructure the disjoint references into an array pattern".into());
        };
        count(
            "disjoint reference pattern",
            items.elems.len(),
            self.n as usize,
        )?;
        let mut names = BTreeSet::new();
        let mut result = vec![];
        for (i, p) in items.elems.iter().enumerate() {
            match p {
                Pat::Wild(_) => {}
                Pat::Ident(id)
                    if id.by_ref.is_none()
                        && id.subpat.is_none()
                        && id.mutability.is_none()
                        && names.insert(id.ident.to_string()) =>
                {
                    result.push((i as u32, &id.ident, self.view(i as u32)));
                }
                _ => return Err("use distinct names or _ for disjoint references".into()),
            }
        }
        Ok(result)
    }

    pub(in super::super) fn payload(
        self,
        pat: &Pat,
        alternatives: bool,
    ) -> Res<Vec<(String, View, bool)>> {
        let inner = match pat {
            Pat::TupleStruct(case)
                if case.path.segments.last().unwrap().ident == "Ok"
                    && case.elems.len() == 1
                    && !matches!(&case.elems[0], Pat::Wild(_)) =>
            {
                &case.elems[0]
            }
            _ => return Ok(vec![]),
        };
        let mut out = vec![];
        for (_, id, mode) in self.names(inner)? {
            if alternatives {
                return Err("split alternative mutable bindings into separate arms".into());
            }
            out.push((id.to_string(), mode, false));
        }
        Ok(out)
    }

    pub(in super::super) fn bind(
        self,
        scope: &mut Scope<'_>,
        pat: &Pat,
        values: Expr,
        code: &mut Code,
    ) -> Res<()> {
        let inputs = scope.save(values, code);
        for (position, id, mode) in self.names(pat)? {
            scope.bind_borrow(
                id,
                mode.place(false).unwrap(),
                item(inputs.clone(), num(position)),
                code,
            )?;
        }
        Ok(())
    }
}

fn and(a: Expr, b: Expr) -> Expr {
    select(a, b, flag(false))
}
fn or(a: Expr, b: Expr) -> Expr {
    select(a, flag(true), b)
}

struct Indices {
    positions: Vec<Expr>,
    // None for individual points, Some(inclusive) for endpoint pairs.
    closed: Option<bool>,
}

impl Scope<'_> {
    fn disjoint_indices(&mut self, arg: &E, code: &mut Code) -> Res<Indices> {
        if let E::Array(list) = borrows::strip(arg) {
            if matches!(list.elems.first().map(borrows::strip), Some(E::Range(_))) {
                if list.elems.len() > 16 {
                    return Err("use up to 16 disjoint indices at a time".into());
                }
                let mut inputs = vec![];
                let mut inclusive = None;
                for v in &list.elems {
                    let E::Range(r) = borrows::strip(v) else {
                        return Err("use the same range type for every index".into());
                    };
                    let (Some(start), Some(end)) = (&r.start, &r.end) else {
                        return Err("each disjoint range needs both endpoints".into());
                    };
                    let closed = matches!(r.limits, syn::RangeLimits::Closed(_));
                    if inclusive.replace(closed).is_some_and(|prev| prev != closed) {
                        return Err("use the same range type for every index".into());
                    }
                    let lo = self.expr(start, Some(&Ty::U32))?;
                    inputs.push(self.save(lo, code));
                    let hi = self.expr(end, Some(&Ty::U32))?;
                    inputs.push(self.save(hi, code));
                }
                return Ok(Indices {
                    positions: inputs,
                    closed: inclusive,
                });
            }
        }
        let hint = match borrows::strip(arg) {
            E::Array(a) => Some(Ty::Array(Box::new(Ty::U32), a.elems.len() as u32)),
            E::Repeat(r) => Some(Ty::Array(Box::new(Ty::U32), unsigned(&r.len)?)),
            _ => None,
        };
        let input = self.expr(arg, hint.as_ref())?;
        let Some((Ty::U32, n)) = input.ty.array() else {
            return Err("use a fixed array of usize indices or explicit ranges".into());
        };
        if n > 16 {
            return Err("use up to 16 disjoint indices at a time".into());
        }
        let values = self.save(input, code);
        Ok(Indices {
            positions: (0..n).map(|i| item(values.clone(), num(i))).collect(),
            closed: None,
        })
    }

    pub(super) fn disjoint(&mut self, m: &syn::ExprMethodCall) -> Res<(Expr, Parts)> {
        count("get_disjoint_mut", m.args.len(), 1)?;
        if m.turbofish.is_some() {
            return Err("infer the disjoint index type and count".into());
        }
        let mut code = vec![];
        let (base, owner) = self.slice_source(m, true, &mut code)?;
        let (t, cap) = base.ty.sequence().unwrap();
        let Indices { positions, closed } = self.disjoint_indices(&m.args[0], &mut code)?;
        let ranges = closed.is_some();
        let closed = closed == Some(true);
        let n = positions.len() as u32 / if ranges { 2 } else { 1 };
        let parts = Parts {
            owner: owner.unwrap(),
            first: self.locals.len() as u32,
            n,
            ranges,
        };
        for (i, v) in positions.into_iter().enumerate() {
            let v = if closed && i % 2 == 1 {
                // End MAX is never in range. Sentinel zero fails the
                // strict comparison used for closed intervals below.
                select(
                    compare("<", v.clone(), num(u32::MAX)),
                    calc("+", v, num(1)),
                    num(0),
                )
            } else {
                v
            };
            self.save(v, &mut code);
        }
        let point = |i| index(parts.first + i);
        let left = |i| point(2 * i);
        let right = |i| point(2 * i + 1);
        let mut status = num(2);
        for i in (0..n).rev() {
            let valid = if ranges {
                and(
                    compare(if closed { "<" } else { "<=" }, left(i), right(i)),
                    compare("<=", right(i), len(&base)),
                )
            } else {
                compare("<", point(i), len(&base))
            };
            let mut clash = flag(false);
            for j in 0..i {
                let overlap = if ranges {
                    and(
                        compare("<", left(i), right(j)),
                        compare("<", left(j), right(i)),
                    )
                } else {
                    compare("==", point(i), point(j))
                };
                clash = or(clash, overlap);
            }
            status = select(valid, select(clash, num(1), status), num(0));
        }
        let checked = self.save(status, &mut code);
        let member = if ranges {
            Ty::Slice(Box::new(t.clone()), cap)
        } else {
            t.clone()
        };
        let refs = (0..n)
            .map(|i| {
                if ranges {
                    segment(&base, left(i), right(i))
                } else {
                    item(base.clone(), point(i))
                }
            })
            .collect();
        let ok = arrays::pack(member, refs);
        let ty = Ty::LocalResult(Box::new(ok.ty.clone()), Box::new(Ty::DisjointError));
        let reason = select(
            compare("==", checked.clone(), num(0)),
            Expr::literal(Ty::DisjointError, 0),
            Expr::literal(Ty::DisjointError, 1),
        );
        let result = select(
            compare("==", checked, num(2)),
            outcomes::wrap(ok, &ty),
            outcomes::absent(Some(reason), &ty),
        );
        Ok((pattern::append(code, result), parts))
    }

    pub(in super::super) fn bind_disjoint(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let (Pat::Slice(_), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        let E::MethodCall(unwrap) = borrows::strip(&init.expr) else {
            return Ok(false);
        };
        if unwrap.method != "unwrap" && unwrap.method != "expect" {
            return Ok(false);
        }
        let E::MethodCall(source) = borrows::strip(&unwrap.receiver) else {
            return Ok(false);
        };
        if source.method != "get_disjoint_mut" {
            return Ok(false);
        }
        if init.diverge.is_some() || unwrap.turbofish.is_some() {
            return Err("bind the unwrapped disjoint array directly".into());
        }
        let (result, parts) = self.disjoint(source)?;
        let inputs = self.method(
            result,
            &unwrap.method.to_string(),
            unwrap.args.iter().collect(),
            None,
        )?;
        parts.bind(self, &local.pat, inputs, code)?;
        Ok(true)
    }

    pub(in super::super) fn disjoint_callback(
        &mut self,
        parts: Parts,
        f: &E,
        input: Expr,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let E::Closure(c) = f else {
            return Err("destructure disjoint references in an inline closure".into());
        };
        count("disjoint callback", c.inputs.len(), 1)?;
        if c.capture.is_some()
            || c.asyncness.is_some()
            || !matches!(c.output, syn::ReturnType::Default)
        {
            return Err("use an ordinary disjoint closure with inferred output".into());
        }
        let names = self.names.clone();
        let loans = self.loaned.clone();
        let mut code = vec![];
        parts.bind(self, &c.inputs[0], input, &mut code)?;
        let out = self.callback_body(&c.body, hint)?;
        self.names = names;
        self.loaned = loans;
        Ok(pattern::append(code, out))
    }
}
