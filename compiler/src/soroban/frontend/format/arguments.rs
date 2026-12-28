//! Evaluate explicit operands once, in source order, even if the
//! template uses the same slot repeatedly or names them in reverse.
use super::*;
use syn::{punctuated::Punctuated, Token};

#[derive(Clone)]
enum Arg {
    Value(Expr),
    Service(&'static str),
}

impl Scope<'_> {
    // Explicit argument expressions and implicit captures have all run
    // by now. Read every raw list occurrence in template order before
    // allocating literals or formatting other fields. An SDK handle is
    // allocated on each read, independent of the source slot.
    fn stage_lists(
        &mut self,
        parts: &mut [Expr],
        positions: &[(usize, usize)],
        code: &mut Code,
    ) -> Res<()> {
        if let [(one, _)] = positions {
            let item = self.debug_value(parts[*one].clone())?;
            parts[*one] = if parts.len() == 1 {
                item
            } else {
                self.save(item, code)
            };
        } else if !positions.is_empty() {
            let mut inputs = Vec::new();
            let mut fields = Vec::new();
            let mut auth = false;
            for &(i, order) in positions {
                inputs.push(parts[i].clone());
                fields.push(if matches!(&parts[i].ty, Ty::Named(_)) {
                    auth = true;
                    DebugField::Arguments {
                        order,
                        ty: parts[i].ty.clone(),
                    }
                } else {
                    DebugField::List
                });
            }
            let render = if auth {
                Render::AuthLists(fields)
            } else {
                Render::ValLists(positions.len())
            };
            let fragments = Expr::call(Op::Render(render), inputs, Ty::Vec(Box::new(Ty::Bytes)));
            let fragments = self.save(fragments, code);
            for (i, &(pos, _)) in positions.iter().enumerate() {
                let index = Expr::literal(Ty::U32, i as u32);
                let fragment =
                    calls::host_expr("vec_get", vec![fragments.clone(), index], Ty::Bytes)
                        .array_view(Ty::OwnedText);
                parts[pos] = if let Ty::Named(name) = &parts[pos].ty {
                    self.record_text(name, &parts[pos], Some(&fragment))?
                } else {
                    fragment
                };
            }
        }
        Ok(())
    }

    fn format_arg(&mut self, expr: &E, code: &mut Code) -> Res<Arg> {
        Ok(match self.handle(expr) {
            Some(Handle::Storage) => Arg::Service("Storage"),
            Some(Handle::Service("events")) => Arg::Service("Events"),
            Some(Handle::Service("logs")) => Arg::Service("Logs"),
            _ => {
                let value = self.expr(expr, None)?;
                Arg::Value(self.save(value, code))
            }
        })
    }

    fn format_part(&mut self, arg: Arg, debug: bool) -> Res<Expr> {
        match arg {
            Arg::Service(label) if debug => Ok(text(label)),
            Arg::Value(value)
                if debug
                    || matches!(
                        value.ty,
                        Ty::Bool | Ty::U32 | Ty::I32 | Ty::U64 | Ty::I64 | Ty::U128 | Ty::I128
                    ) =>
            {
                self.debug_value(value)
            }
            Arg::Value(value) if value.ty.string_storage() || matches!(value.ty, Ty::Text(_)) => {
                Ok(value.array_view(Ty::OwnedText))
            }
            _ => Err("use {:?} to request guest Debug text".into()),
        }
    }

    pub(in super::super) fn format_text(&mut self, m: &syn::Macro) -> Res<Expr> {
        let args = m
            .parse_body_with(Punctuated::<E, Token![,]>::parse_terminated)
            .map_err(|e| e.to_string())?;
        let mut args = args.iter();
        let Some(E::Lit(syn::ExprLit {
            lit: syn::Lit::Str(template),
            ..
        })) = args.next()
        else {
            return Err("format! requires a literal template".into());
        };
        let mut code = vec![];
        let mut slots = Vec::new();
        let mut names = BTreeMap::new();
        for expr in args {
            let expr = if let E::Assign(bind) = expr {
                let name = path(&bind.left)?;
                if name.contains("::") || names.insert(name.clone(), slots.len()).is_some() {
                    return Err(format!("invalid or duplicate format argument {name}"));
                }
                &bind.right
            } else if names.is_empty() {
                expr
            } else {
                return Err("positional argument after named format argument".into());
            };
            slots.push(self.format_arg(expr, &mut code)?);
        }
        let mut next = 0usize;
        let mut used = BTreeSet::new();
        let mut parts = vec![];
        let mut lists = vec![];
        let mut literal = String::new();
        let template = template.value();
        let mut chars = template.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '{' && chars.next_if_eq(&'{').is_none() {
                if !literal.is_empty() {
                    parts.push(text(&literal));
                    literal.clear();
                }
                let mut field = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => field.push(c),
                        None => return Err("unclosed format field".into()),
                    }
                }
                let (name, style) = field.split_once(':').unwrap_or((&field, ""));
                let index = if name.is_empty() {
                    let current = next;
                    next += 1;
                    current
                } else if let Ok(n) = name.parse::<usize>() {
                    n
                } else if let Some(i) = names.get(name) {
                    *i
                } else {
                    let local =
                        syn::parse_str::<syn::Ident>(name).map_err(|_| "invalid format field")?;
                    let expr = syn::parse_quote!(#local);
                    names.insert(name.to_owned(), slots.len());
                    slots.push(self.format_arg(&expr, &mut code)?);
                    slots.len() - 1
                };
                let arg = slots.get(index).ok_or("missing format argument")?.clone();
                used.insert(index);
                if !matches!(style, "" | "?") {
                    return Err("use {} or {:?} without width or precision".into());
                }
                if let (Arg::Value(value), "?") = (&arg, style) {
                    if matches!(&value.ty, Ty::Vec(t) if **t == Ty::Val)
                        || matches!(&value.ty, Ty::Named(name)
                            if self.defs.origins.sdk_type(name) && records::has_arguments(name))
                    {
                        lists.push((parts.len(), index));
                        parts.push(value.clone());
                        continue;
                    }
                }
                parts.push(self.format_part(arg, style == "?")?);
            } else if ch == '}' && chars.next_if_eq(&'}').is_none() {
                return Err("unmatched '}' in format string".into());
            } else {
                literal.push(ch);
            }
        }
        if used.len() != slots.len() {
            return Err("unused format argument".into());
        }
        if !literal.is_empty() {
            parts.push(text(&literal));
        }
        self.stage_lists(&mut parts, &lists, &mut code)?;
        Ok(pattern::append(code, joined(parts)))
    }
}
