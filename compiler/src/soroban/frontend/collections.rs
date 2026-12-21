//! Lower SDK array constructors, collection literals and range expressions.
//! A range receiver is evaluated once, before its start and end bounds.
use super::*;
use calls::host_expr;

impl Scope<'_> {
    pub(super) fn array_literal(&mut self, kind: &str, arg: &E, hint: Option<&Ty>) -> Res<Expr> {
        let array = match arg {
            E::Reference(r) if r.mutability.is_none() => &*r.expr,
            a => a,
        };
        let bytes = matches!(kind, "bytes" | "bytesn");
        let value = match array {
            E::Array(a) => self.collection(kind, a.elems.iter().collect(), hint)?,
            E::Repeat(r) if bytes => {
                let n = unsigned(&r.len)?;
                if n > 65536 {
                    return Err("byte array literal exceeds 65536 bytes".into());
                }
                let b = u8::try_from(unsigned(&r.expr)?).map_err(|_| "byte must be in 0..=255")?;
                Expr::call(Op::Data(vec![b; n as usize]), vec![], Ty::BytesN(n))
            }
            _ if bytes => {
                let v = self.expr(array, None)?;
                if !(matches!(v.ty, Ty::BytesN(_)) || kind == "bytes" && v.ty == Ty::Bytes) {
                    return Err("expected a fixed-size byte array".into());
                }
                v
            }
            _ => return Err(format!("expected an array literal for {kind}")),
        };
        if kind == "bytes" {
            value.expect(&Ty::Bytes)
        } else {
            Ok(value)
        }
    }

    pub(super) fn collection(&mut self, name: &str, args: Args, hint: Option<&Ty>) -> Res<Expr> {
        match name {
            "bytes" | "bytesn" => {
                let data = args
                    .iter()
                    .map(|e| {
                        u8::try_from(unsigned(e)?).map_err(|_| "byte must be in 0..=255".to_owned())
                    })
                    .collect::<Res<Vec<u8>>>()?;
                Ok(Expr::call(
                    Op::Data(data.clone()),
                    vec![],
                    Ty::BytesN(data.len() as u32),
                ))
            }
            "map" => {
                let mut ty = hint.filter(|t| matches!(t, Ty::Map(..))).cloned();
                let mut map = None;
                for entry in args {
                    let E::Tuple(pair) = entry else {
                        return Err("map! expects (key, value) entries".into());
                    };
                    count("map! entry", pair.elems.len(), 2)?;
                    let (key_ty, val_ty) = match &ty {
                        Some(Ty::Map(k, v)) => (Some(&**k), Some(&**v)),
                        _ => (None, None),
                    };
                    let key = self.expr(&pair.elems[0], key_ty)?;
                    let val = self.expr(&pair.elems[1], val_ty)?;
                    let t = ty.get_or_insert_with(|| {
                        Ty::Map(Box::new(key.ty.clone()), Box::new(val.ty.clone()))
                    });
                    let before = map.unwrap_or_else(|| host_expr("map_new", vec![], t.clone()));
                    map = Some(host_expr("map_put", vec![before, key, val], t.clone()));
                }
                Ok(map.unwrap_or_else(|| {
                    host_expr(
                        "map_new",
                        vec![],
                        ty.unwrap_or_else(|| Ty::Map(Box::new(Ty::Val), Box::new(Ty::Val))),
                    )
                }))
            }
            _ => {
                let mut items = vec![];
                let mut elem = match hint {
                    Some(Ty::Vec(t)) => Some(*t.clone()),
                    _ => None,
                };
                for e in args {
                    let v = self.expr(e, elem.as_ref())?;
                    elem = Some(v.ty.clone());
                    items.push(v);
                }
                Ok(Expr::call(
                    Op::Pack(vec![]),
                    items,
                    Ty::Vec(Box::new(elem.unwrap_or(Ty::Val))),
                ))
            }
        }
    }

    pub(super) fn concat(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        count("concat", m.args.len(), 0)?;
        let input = self.expr(&m.receiver, None)?;
        let ty = match &input.ty {
            Ty::Vec(t) if matches!(**t, Ty::Vec(_)) => *t.clone(),
            _ => return Err("concat expects a vector of vectors".into()),
        };
        let mut code = vec![];
        let pages = self.save(input, &mut code);
        let n = self.save(
            host_expr("vec_len", vec![pages.clone()], Ty::U32),
            &mut code,
        );
        let index = self.locals.len() as u32;
        let i = self.save(Expr::literal(Ty::U32, 0), &mut code);
        let output = self.locals.len() as u32;
        let collected = self.save(host_expr("vec_new", vec![], ty.clone()), &mut code);
        let test = self.arithmetic("<", i.clone(), n)?;
        let page = host_expr("vec_get", vec![pages, i.clone()], ty.clone());
        let mut body = host_expr("vec_append", vec![collected.clone(), page], ty.clone()).code;
        body.push(Step::Set(output));
        body.extend(self.arithmetic("+", i, Expr::literal(Ty::U32, 1))?.code);
        body.push(Step::Set(index));
        body.extend(Expr::void().code);
        code.extend(expr::bounded(test.code, body, expr::loop_bound(&m.attrs)?)?);
        code.push(Step::Drop);
        code.extend(collected.code);
        Ok(Expr { ty, code })
    }

    pub(super) fn slice(&mut self, value: Expr, range: &syn::ExprRange) -> Res<Expr> {
        let mut code = vec![];
        let recv = self.save(value, &mut code);
        let start = match &range.start {
            Some(e) => self.expr(e, Some(&Ty::U32))?,
            None => Expr::literal(Ty::U32, 0),
        };
        let mut end = match &range.end {
            Some(e) => self.expr(e, Some(&Ty::U32))?,
            None => self.method(recv.clone(), "len", vec![], None)?,
        };
        if matches!(range.limits, syn::RangeLimits::Closed(_)) {
            end = self.arithmetic("+", end, Expr::literal(Ty::U32, 1))?;
        }
        let ty = recv.ty.clone();
        let id = if ty == Ty::Bytes {
            "bytes_slice"
        } else {
            "vec_slice"
        };
        code.extend(host_expr(id, vec![recv, start, end], ty.clone()).code);
        Ok(Expr { ty, code })
    }
}
