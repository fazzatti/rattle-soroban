//! A match binds its scrutinee once, even when evaluating it had effects.
use super::*;
use expr::branch;
use quote::ToTokens;

// Keep the number of possible constructors at each level. A list of
// matching leaves alone cannot distinguish Ok(Ok(_)) from all of Ok(_).
type Pattern = Vec<(String, usize)>;

fn exhaustive(paths: &[&[(String, usize)]]) -> bool {
    let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
    for path in paths {
        if path.is_empty() {
            return true;
        }
        groups.entry(&path[0].0).or_default().push(&path[1..]);
    }
    !paths.is_empty() && groups.len() == paths[0][0].1 && groups.values().all(|g| exhaustive(g))
}

impl Scope<'_> {
    pub(super) fn matches(&mut self, m: &syn::Macro) -> Res<Expr> {
        let (value, pat) = m
            .parse_body_with(|input: syn::parse::ParseStream| {
                let expr = input.parse::<E>()?;
                input.parse::<syn::Token![,]>()?;
                let pat = input.call(syn::Pat::parse_single)?;
                input.parse::<Option<syn::Token![,]>>()?;
                Ok((expr, pat))
            })
            .map_err(|_| "expected matches!(value, pattern)")?;
        self.pattern(
            &syn::parse_quote!(match (#value) { #pat => true, _ => false }),
            Some(&Ty::Bool),
        )
    }

    // Rust makes the new names visible only past the let statement.
    // Check the fallback first in the outer scope. Its final return is
    // required so no path can reach the bindings with absent values.
    pub(super) fn let_else(
        &mut self,
        pat: &syn::Pat,
        value: Expr,
        otherwise: &E,
        code: &mut Code,
    ) -> Res<()> {
        if !matches!(otherwise, E::Block(b) if matches!(b.block.stmts.last(), Some(syn::Stmt::Expr(E::Return(_), _))))
        {
            return Err("end the let-else block with a return".into());
        }
        let value = self.save(value, code);
        let fallback = self.expr(otherwise, None)?;
        let mut bind = vec![];
        let (_, test) = self.arm(&value, pat, &mut bind)?;
        code.extend(test.code);
        bind.extend(Expr::void().code);
        code.push(Step::If(bind, fallback.code));
        code.push(Step::Drop);
        Ok(())
    }

    fn arm(&mut self, value: &Expr, pat: &syn::Pat, prefix: &mut Code) -> Res<(Pattern, Expr)> {
        let count_cases = match &value.ty {
            Ty::Bool | Ty::Option(_) | Ty::Result(..) | Ty::LocalResult(..) | Ty::InvokeError => 2,
            Ty::Named(n) => match &self.defs.types[n] {
                Data::Enum(c, _) => c.len(),
                Data::Union(c) => c.len(),
                _ => 0,
            },
            _ => 0,
        };
        let (key, args) = match pat {
            syn::Pat::Path(p) => (
                p.path.to_token_stream().to_string().replace(' ', ""),
                vec![],
            ),
            syn::Pat::TupleStruct(p) => (
                p.path.to_token_stream().to_string().replace(' ', ""),
                p.elems.iter().collect::<Vec<_>>(),
            ),
            syn::Pat::Ident(p) if p.ident == "None" => ("None".into(), vec![]),
            syn::Pat::Lit(l) => {
                let v = self.expr(&E::Lit(l.clone()), Some(&value.ty))?;
                return Ok((
                    vec![(l.to_token_stream().to_string(), count_cases)],
                    self.arithmetic("==", value.clone(), v)?,
                ));
            }
            _ => return Err("expected an enum case, literal or _".into()),
        };
        let mut bindings = vec![];
        let mut test = match &value.ty {
            Ty::Option(inner) if matches!(key.as_str(), "Some" | "None") => {
                let test = Expr::call(Op::IsSome, vec![value.clone()], Ty::Bool);
                if key == "Some" {
                    bindings.push(Expr::call(Op::Unwrap, vec![value.clone()], *inner.clone()));
                    test
                } else {
                    self.arithmetic("==", test, Expr::literal(Ty::Bool, 0))?
                }
            }
            Ty::LocalResult(ok, error) if matches!(key.as_str(), "Ok" | "Err") => {
                let test = fallible::status(value);
                if key == "Ok" {
                    bindings.push(fallible::payload(value, ok));
                    test
                } else {
                    if **error == Ty::Void && !matches!(args.as_slice(), [syn::Pat::Wild(_)]) {
                        return Err("use Err(_) to handle a conversion error".into());
                    }
                    bindings.push(fallible::payload(value, error));
                    self.arithmetic("==", test, Expr::literal(Ty::Bool, 0))?
                }
            }
            Ty::Result(ok, error) if matches!(key.as_str(), "Ok" | "Err") => {
                let test = Expr::call(Op::IsSome, vec![value.clone()], Ty::Bool);
                if key == "Ok" {
                    bindings.push(Expr::call(Op::Unwrap, vec![value.clone()], *ok.clone()));
                    test
                } else {
                    bindings.push(Expr::call(
                        Op::UnwrapError,
                        vec![value.clone()],
                        *error.clone(),
                    ));
                    self.arithmetic("==", test, Expr::literal(Ty::Bool, 0))?
                }
            }
            Ty::InvokeError
                if matches!(key.as_str(), "InvokeError::Abort" | "InvokeError::Contract") =>
            {
                let test = Expr::call(Op::IsContractError, vec![value.clone()], Ty::Bool);
                if key == "InvokeError::Contract" {
                    bindings.push(Expr::call(Op::ErrorCode, vec![value.clone()], Ty::U32));
                    test
                } else {
                    self.arithmetic("==", test, Expr::literal(Ty::Bool, 0))?
                }
            }
            Ty::Named(id) if key.starts_with(&format!("{id}::")) => {
                if let Data::Union(variants) = &self.defs.types[id] {
                    let case = key.split_once("::").unwrap().1;
                    let fields = variants.get(case).ok_or("unknown union case")?;
                    for (i, t) in fields.iter().enumerate() {
                        bindings.push(Expr::call(
                            Op::Field((i + 1).to_string()),
                            vec![value.clone()],
                            t.clone(),
                        ));
                    }
                    let tag = Expr::call(Op::Field("0".into()), vec![value.clone()], Ty::Symbol);
                    let symbol = Expr::call(Op::Data(case.as_bytes().to_vec()), vec![], Ty::Symbol);
                    self.arithmetic("==", tag, symbol)?
                } else {
                    let expected = self.local(&key, None)?;
                    self.arithmetic("==", value.clone(), expected)?
                }
            }
            _ => return Err("pattern does not match the value type".into()),
        };
        count(&key, args.len(), bindings.len())?;
        let mut path = vec![(key, count_cases)];
        for (arg, binding) in args.iter().zip(bindings) {
            match arg {
                syn::Pat::Wild(_) => {}
                syn::Pat::Tuple(t) if t.elems.is_empty() && binding.ty == Ty::Void => {}
                syn::Pat::Ident(p) if p.ident != "None" && p.subpat.is_none() => {
                    let slot = self.bind(&p.ident.to_string(), binding.ty, false)?;
                    prefix.extend(binding.code);
                    prefix.push(Step::Set(slot));
                }
                syn::Pat::Path(_)
                | syn::Pat::TupleStruct(_)
                | syn::Pat::Lit(_)
                | syn::Pat::Ident(_)
                    if args.len() == 1 =>
                {
                    // Only inspect a payload after its enclosing arm matched.
                    let (nested, inner) = self.arm(&binding, arg, prefix)?;
                    path.extend(nested);
                    test = branch(test, inner, Expr::literal(Ty::Bool, 0))?;
                }
                _ => return Err("expected a variant binding".into()),
            }
        }
        Ok((path, test))
    }

    pub(super) fn pattern(&mut self, m: &syn::ExprMatch, hint: Option<&Ty>) -> Res<Expr> {
        let value = self.expr(&m.expr, None)?;
        let slot = self.locals.len() as u32;
        self.locals.push(value.ty.clone());
        let mut code = value.code;
        code.push(Step::Set(slot));
        let arg = Expr::one(value.ty, Step::Get(slot));
        let mut seen: Vec<Pattern> = vec![];
        let mut parts = vec![];
        let mut fallback = None;
        let mut ty = hint.cloned();
        for arm in &m.arms {
            if fallback.is_some() || arm.guard.is_some() {
                return Err("expected unguarded arms and a final fallback".into());
            }
            let names = self.names.clone();
            if matches!(arm.pat, syn::Pat::Wild(_)) {
                fallback = Some(self.expr(&arm.body, ty.as_ref())?);
            } else {
                let mut prefix = vec![];
                let (pattern, test) = self.arm(&arg, &arm.pat, &mut prefix)?;
                if seen.iter().any(|previous| pattern.starts_with(previous)) {
                    return Err("duplicate match arm".into());
                }
                seen.push(pattern);
                let body = self.expr(&arm.body, ty.as_ref())?;
                ty = Some(body.ty.clone());
                prefix.extend(body.code);
                parts.push((
                    test,
                    Expr {
                        ty: body.ty,
                        code: prefix,
                    },
                ));
            }
            self.names = names;
        }
        let mut result = if let Some(fallback) = fallback {
            fallback
        } else {
            if !exhaustive(&seen.iter().map(Vec::as_slice).collect::<Vec<_>>()) {
                return Err("non-exhaustive match".into());
            }
            Expr::call(Op::Assert, vec![Expr::literal(Ty::Bool, 0)], ty.unwrap())
        };
        for (test, yes) in parts.into_iter().rev() {
            result = branch(test, yes, result)?
        }
        code.extend(result.code);
        Ok(Expr {
            ty: result.ty,
            code,
        })
    }
}
