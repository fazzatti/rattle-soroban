//! Lower Rust's value combinators to the same conditional control flow
//! used for if-let. Ordinary arguments are evaluated eagerly, callbacks
//! only on their selected arm. Receivers are always evaluated once.
use super::*;
use expr::select;

use outcomes::{absent, get, parts, present, wrap};

fn prefix(mut code: Code, output: Expr) -> Expr {
    code.extend(output.code);
    Expr {
        ty: output.ty,
        code,
    }
}

// A leading literal is the discriminant only if the payload cannot pop
// it. Do not move or erase any payload instruction, even on the None path.
fn isolated_payload(body: &[Step]) -> bool {
    body.iter().try_fold(0usize, |depth, step| match step {
        Step::Get(_) => Some(depth + 1),
        Step::Set(_) | Step::Drop => depth.checked_sub(1),
        Step::Call(call) => Some(depth.checked_sub(call.args.len())? + 1),
        _ => None,
    }) == Some(1)
}

fn scalar(ty: &Ty) -> bool {
    ty.primitive() || ty.parse_tag() || matches!(ty, Ty::Bool | Ty::Char)
}

// Project only an immediate word. A host object read back from a vector
// can have a different relative handle. For wide integers require the
// exact small-value range used by backend/integers.rs.
fn immediate_payload(ty: &Ty, body: &[Step]) -> bool {
    if !ty.primitive() {
        return scalar(ty);
    }
    let (width, signed) = ty.integer().unwrap();
    width <= 32
        || matches!(body,
        [Step::Call(Call { op: Op::Literal(n), .. })] if small_literal(n, signed))
}

// Moving a literal across another host request is safe only when
// materializing the literal does not allocate an object of its own.
fn small_literal(n: &str, signed: bool) -> bool {
    n.parse::<i64>().is_ok_and(|n| {
        if signed {
            (-(1i64 << 55)..(1i64 << 55)).contains(&n)
        } else {
            (0..(1i64 << 56)).contains(&n)
        }
    })
}

// Even an empty SDK collection, a byte literal or a boxed integer can
// allocate a relative object handle. Reading it before get_contract_data
// changes the observed payload of a hit and can fail before a bad read.
pub(super) fn allocation_free_default(v: &Expr) -> bool {
    match v.code.as_slice() {
        [Step::Get(_)] => true,
        [Step::Call(Call {
            op: Op::Literal(n),
            ret,
            ..
        })] => ret
            .integer()
            .is_none_or(|(width, signed)| width <= 32 || small_literal(n, signed)),
        _ => false,
    }
}

// A freshly constructed local Result is a private (status, payload)
// vector. Neither the pair nor its inactive arm escapes an immediate
// .ok() or .err(). Preserve the selected field's ordinary type check.
fn direct_projection(value: &Expr, want_ok: bool) -> Option<Expr> {
    let (
        Ty::LocalResult(ok, err),
        [Step::Call(Call {
            op: Op::Literal(bit),
            args: flag_args,
            ret: Ty::Bool,
        }), body @ .., Step::Call(Call {
            op: Op::Pack(keys),
            args,
            ret,
        })],
    ) = (&value.ty, value.code.as_slice())
    else {
        return None;
    };
    let active_ok = bit == "1";
    let active = if active_ok { ok } else { err };
    let selected = if want_ok { ok } else { err };
    if !matches!(bit.as_str(), "0" | "1")
        || !flag_args.is_empty()
        || !keys.is_empty()
        || ret != &value.ty
        || !matches!(&args[..], [Ty::Bool, ty] if ty == active.as_ref())
        || !scalar(selected)
        || !immediate_payload(active, body)
        || !isolated_payload(body)
    {
        return None;
    }
    let target = (**selected).clone().optional();
    let mut code = body.to_vec();
    if active_ok != want_ok {
        code.push(Step::Drop);
        return Some(prefix(code, absent(None, &target)));
    }
    let payload = Expr {
        ty: (**active).clone(),
        code,
    };
    let checked = Expr::call(Op::Check, vec![payload], (**active).clone());
    Some(wrap(checked, &target))
}

#[cfg(test)]
#[path = "../../../tests/internal/result_projection.rs"]
mod result_projection;

pub(super) fn explicit_message(expr: &E) -> Res<()> {
    if matches!(
        expr,
        E::Lit(syn::ExprLit {
            lit: syn::Lit::Str(_),
            ..
        })
    ) {
        Ok(())
    } else {
        Err("use a literal message for expect or expect_err".into())
    }
}

impl Scope<'_> {
    pub(super) fn combinator(
        &mut self,
        recv: &Expr,
        id: &str,
        args: &[&E],
        hint: Option<&Ty>,
        view: views::View,
    ) -> Res<Option<Expr>> {
        let item = match hint {
            Some(Ty::Option(t) | Ty::LocalOption(t) | Ty::Result(t, _) | Ty::LocalResult(t, _)) => {
                Some(&**t)
            }
            _ => None,
        };
        let mut code = vec![];
        if recv.ty == Ty::Bool {
            let yes = match (id, args) {
                ("then", [f]) => self.callback(f, vec![], false, item)?,
                ("then_some", [arg]) => {
                    let test = self.save(recv.clone(), &mut code);
                    let v = self.expr(arg, item)?;
                    let v = self.save(v, &mut code);
                    let ty = v.ty.clone().optional();
                    ty.valid(self.defs)?;
                    return Ok(Some(prefix(
                        code,
                        select(test, wrap(v, &ty), absent(None, &ty)),
                    )));
                }
                _ => return Ok(None),
            };
            let ty = yes.ty.clone().optional();
            ty.valid(self.defs)?;
            return Ok(Some(select(
                recv.clone(),
                wrap(yes, &ty),
                absent(None, &ty),
            )));
        }
        let Some((ok, err)) = parts(&recv.ty) else {
            return Ok(None);
        };
        if args.is_empty() && matches!(id, "flatten" | "transpose") {
            return self.nested_outcome(recv, id).map(Some);
        }
        if outcomes::packed(&recv.ty) && matches!(id, "expect" | "expect_err") {
            return Ok(None);
        }
        if args.is_empty() && matches!(id, "as_ref" | "copied" | "cloned") {
            return Ok(Some(recv.clone()));
        }
        if !matches!(
            id,
            "map"
                | "and_then"
                | "map_or"
                | "map_or_else"
                | "ok_or_else"
                | "or_else"
                | "is_some_and"
                | "is_none_or"
                | "is_ok_and"
                | "is_err_and"
                | "unwrap_or_else"
                | "filter"
                | "inspect"
                | "inspect_err"
                | "map_err"
                | "ok"
                | "err"
                | "expect"
                | "expect_err"
                | "or"
                | "and"
                | "xor"
                | "zip"
                | "unzip"
        ) {
            return Ok(None);
        }
        if args.is_empty() && matches!(id, "ok" | "err") {
            if let Some(projected) = direct_projection(recv, id == "ok") {
                projected.ty.valid(self.defs)?;
                return Ok(Some(projected));
            }
        }
        let value = self.save(recv.clone(), &mut code);
        let test = present(&value);
        let inner = || get(&value, ok);
        let error = || err.map(|t| outcomes::error(&value, t));
        let fallback_args = || error().into_iter().collect();
        let output = match (id, args) {
            ("expect", [msg]) => {
                explicit_message(msg)?;
                inner()
            }
            ("expect_err", [msg]) if err.is_some() => {
                explicit_message(msg)?;
                error().unwrap()
            }
            ("unwrap_or_else", [f]) => {
                let default = view.apply(self, f, fallback_args(), true, Some(ok))?;
                select(test, inner(), default)
            }
            ("is_some_and" | "is_none_or", [f]) if err.is_none() => {
                let check = view.apply(self, f, vec![inner()], false, Some(&Ty::Bool))?;
                select(
                    test,
                    check,
                    Expr::literal(Ty::Bool, u8::from(id == "is_none_or")),
                )
            }
            ("is_ok_and" | "is_err_and", [f]) if err.is_some() => {
                let no = Expr::literal(Ty::Bool, 0);
                if id == "is_ok_and" {
                    select(
                        test,
                        view.apply(self, f, vec![inner()], false, Some(&Ty::Bool))?,
                        no,
                    )
                } else {
                    select(
                        test,
                        no,
                        view.apply(self, f, fallback_args(), true, Some(&Ty::Bool))?,
                    )
                }
            }
            ("map", [f]) => {
                let v = view.apply(self, f, vec![inner()], false, item)?;
                let ty = v.ty.clone().outcome(err, self.defs);
                ty.valid(self.defs)?;
                select(test, wrap(v, &ty), absent(error(), &ty))
            }
            ("map_err", [f]) if err.is_some() => {
                let suggested = match hint {
                    Some(Ty::Result(_, e) | Ty::LocalResult(_, e)) => Some(&**e),
                    _ => None,
                };
                let e = view.apply(self, f, fallback_args(), true, suggested)?;
                let ty = ok.clone().outcome(Some(&e.ty), self.defs);
                ty.valid(self.defs)?;
                select(test, wrap(inner(), &ty), absent(Some(e), &ty))
            }
            ("map_or" | "map_or_else", [default, f]) => {
                let yes = view.apply(self, f, vec![inner()], false, hint)?;
                let no = if id == "map_or" {
                    let v = self.expr(default, Some(&yes.ty))?;
                    self.save(v, &mut code)
                } else {
                    view.apply(self, default, fallback_args(), true, Some(&yes.ty))?
                };
                select(test, yes, no)
            }
            ("ok" | "err", []) if err.is_some() => {
                let v = if id == "ok" {
                    inner()
                } else {
                    error().unwrap()
                };
                let ty = v.ty.clone().optional();
                ty.valid(self.defs)?;
                let some = wrap(v, &ty);
                let none = absent(None, &ty);
                if id == "ok" {
                    select(test, some, none)
                } else {
                    select(test, none, some)
                }
            }
            ("ok_or_else", [f]) if err.is_none() => {
                let e = self.callback(f, vec![], false, None)?;
                let ty = ok.clone().outcome(Some(&e.ty), self.defs);
                ty.valid(self.defs)?;
                select(test, wrap(inner(), &ty), absent(Some(e), &ty))
            }
            ("and" | "and_then", [arg]) => {
                let next = if id == "and" {
                    let other = self.expr(arg, hint)?;
                    self.save(other, &mut code)
                } else {
                    view.apply(self, arg, vec![inner()], false, hint)?
                };
                if parts(&next.ty).is_none_or(|(_, e)| e != err) {
                    return Err("and/and_then must preserve the optional or error type".into());
                }
                let target = next.ty.clone();
                select(test, next, absent(error(), &target))
            }
            ("or" | "or_else", [arg]) => {
                // An or-expression can replace the error type. Infer it from
                // the other result, using the old type only for bare Ok/None.
                let source = match arg {
                    E::Closure(f) if matches!(f.output, syn::ReturnType::Default) => &*f.body,
                    _ => *arg,
                };
                let needs_type = matches!(source, E::Path(p) if p.path.is_ident("None"))
                    || matches!(source,E::Call(c) if matches!(&*c.func,E::Path(p) if p.path.is_ident("Ok")));
                let target = hint.or(needs_type.then_some(&recv.ty));
                let next = if id == "or" {
                    let other = self.expr(arg, target)?;
                    self.save(other, &mut code)
                } else {
                    view.apply(self, arg, fallback_args(), true, target)?
                };
                if parts(&next.ty).is_none_or(|(t, e)| t != ok || e.is_some() != err.is_some()) {
                    return Err("or/or_else must preserve the success type".into());
                }
                select(test, wrap(inner(), &next.ty), next)
            }
            ("filter", [f]) if err.is_none() => {
                let keep = self.callback_with_setup(
                    f,
                    vec![inner()],
                    &[view.depth() + 1],
                    Some(&Ty::Bool),
                    None,
                )?;
                let none = absent(None, &recv.ty);
                select(test, select(keep, value.clone(), none.clone()), none)
            }
            ("inspect", [f]) | ("inspect_err", [f]) if id == "inspect" || err.is_some() => {
                let inputs = if id == "inspect" {
                    vec![inner()]
                } else {
                    fallback_args()
                };
                let action = self.callback_with_setup(
                    f,
                    inputs,
                    &[view.depth() + 1],
                    Some(&Ty::Void),
                    None,
                )?;
                let effect = if id == "inspect" {
                    select(test, action, Expr::void())
                } else {
                    select(test, Expr::void(), action)
                };
                code.extend(effect.code);
                code.push(Step::Drop);
                value
            }
            ("xor", [arg]) if err.is_none() => {
                let other = self.expr(arg, Some(&recv.ty))?;
                let other = self.save(other, &mut code);
                select(
                    test,
                    select(present(&other), absent(None, &recv.ty), value),
                    other,
                )
            }
            ("zip", [arg]) if err.is_none() => {
                let other = self.expr(arg, None)?;
                let other = self.save(other, &mut code);
                let (Ty::Option(t) | Ty::LocalOption(t)) = &other.ty else {
                    return Err("zip expects another Option".into());
                };
                let pair = Ty::Tuple(vec![ok.clone(), *t.clone()]);
                let tuple = Expr::call(
                    Op::Pack(vec![]),
                    vec![inner(), get(&other, t)],
                    pair.clone(),
                );
                let ty = pair.optional();
                let both = self.arithmetic("&&", test, present(&other))?;
                select(both, wrap(tuple, &ty), absent(None, &ty))
            }
            ("unzip", []) if err.is_none() => {
                let Ty::Tuple(fields) = ok else {
                    return Err("unzip expects an optional pair".into());
                };
                count("unzip", fields.len(), 2)?;
                let mut elements = Vec::new();
                for (i, t) in fields.iter().enumerate() {
                    let field = self.project(inner(), i.to_string())?;
                    let ty = t.clone().optional();
                    ty.valid(self.defs)?;
                    elements.push(select(test.clone(), wrap(field, &ty), absent(None, &ty)));
                }
                let ty = Ty::Tuple(elements.iter().map(|e| e.ty.clone()).collect());
                Expr::call(Op::Pack(vec![]), elements, ty)
            }
            _ => return Err(format!("invalid {id} operation on {:?}", recv.ty)),
        };
        Ok(Some(prefix(code, output)))
    }
}
