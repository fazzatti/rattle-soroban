//! Storage update callbacks are inlined. Both the key and the callback
//! run once, in that order. On Err the callback's own effects remain, but
//! try_update does not issue a final set.
use super::*;

impl Key {
    fn capture(&mut self, scope: &mut Scope<'_>, code: &mut Code) {
        code.append(&mut self.code);
        let start = scope.locals.len() as u32;
        let end = start + self.types.len() as u32;
        scope.locals.extend(self.types.iter().cloned());
        code.extend((start..end).rev().map(Step::Set));
        self.code.extend((start..end).map(Step::Get));
    }
}

fn exits(steps: &[Step]) -> bool {
    steps.iter().any(|step| match step {
        Step::Return => true,
        Step::If(a, b) | Step::While(a, b) => exits(a) || exits(b),
        _ => false,
    })
}

impl Scope<'_> {
    pub(super) fn update(
        &mut self,
        domain: Store,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let fallible = m.method == "try_update";
        count(&m.method.to_string(), m.args.len(), 2)?;
        let E::Closure(f) = &m.args[1] else {
            return Err("pass an inline closure to storage update".into());
        };
        if f.asyncness.is_some()
            || f.constness.is_some()
            || f.movability.is_some()
            || f.lifetimes.is_some()
            || f.inputs.len() != 1
        {
            return Err("the update closure takes one Option<T> parameter".into());
        }
        let (pat, declared) = match &f.inputs[0] {
            syn::Pat::Type(p) => {
                let Ty::Option(t) = self.defs.names.parse(&p.ty)? else {
                    return Err("the update argument must be an Option<T>".into());
                };
                (&*p.pat, Some(*t))
            }
            p => (p, None),
        };
        let explicit = type_args(m, &self.defs.names)?;
        let returned = match &f.output {
            syn::ReturnType::Type(_, t) => Some(self.defs.names.parse(t)?),
            _ => None,
        };
        let output = explicit.as_ref().or(returned.as_ref()).or(hint);
        let mut key = self.storage_key(domain, &m.args[0])?;
        let id = key.id(domain);
        let known = self
            .schema
            .typed
            .get(&id)
            .map(|s| self.schema.entries[s].value.clone());
        let value = declared
            .or(known)
            .or_else(|| match (output, fallible) {
                (Some(Ty::Result(v, _)), true) => Some(*v.clone()),
                (t, false) => t.cloned(),
                _ => None,
            })
            .ok_or("annotate the update closure, for example |entry: Option<u32>|")?;
        let ret = if fallible {
            let Some(Ty::Result(ok, err)) = output else {
                return Err("specify the Result<T, E> returned by try_update".into());
            };
            if **ok != value {
                return Err("try_update must return the stored type on success".into());
            }
            Ty::Result(ok.clone(), err.clone())
        } else {
            value.clone()
        };
        if explicit.iter().chain(returned.iter()).any(|t| *t != ret) {
            return Err("update must return the stored type".into());
        }
        ret.valid(self.defs)?;
        let optional = Ty::Option(Box::new(value.clone()));
        optional.valid(self.defs)?;
        let id = self.schema.declare(domain, &key, Some(&value))?;
        let mut code = vec![];
        key.capture(self, &mut code);
        let old = key.clone().call(id.clone(), "lookup", vec![], optional);
        let saved = self.names.clone();
        self.bind_value(pat, old, &mut code)?;
        let next = self.expr(&f.body, Some(&ret))?;
        self.names = saved;
        if exits(&next.code) {
            return Err("finish an update closure with its value instead of return or ?".into());
        }
        let next = self.save(next, &mut code);
        if fallible {
            code.extend(Expr::call(Op::IsSome, vec![next.clone()], Ty::Bool).code);
            let inner = Expr::call(Op::Unwrap, vec![next.clone()], value);
            let write = key.call(id, "set", vec![inner], Ty::Void);
            code.push(Step::If(write.code, Expr::void().code));
        } else {
            code.extend(key.call(id, "set", vec![next.clone()], Ty::Void).code)
        }
        code.push(Step::Drop);
        code.extend(next.code);
        Ok(Expr { ty: ret, code })
    }
}
