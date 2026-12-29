//! Soroban's release profile discards the text of a panic. Its arguments
//! still evaluate, in source order, on the failing path. Debug assertions
//! only type-check their inputs and cannot contribute proof assumptions.
use super::*;
mod logs;

fn literal(e: &E) -> bool {
    matches!(
        e,
        E::Lit(syn::ExprLit {
            lit: syn::Lit::Str(_),
            ..
        })
    )
}

impl Scope<'_> {
    // Parse fixed-position and named placeholders. Avoid formatting data
    // inside the guest. Keep side effects even for unused formatting flags.
    fn message(&mut self, name: &str, args: &[&E]) -> Res<Code> {
        let Some((message, values)) = args.split_first() else {
            return Ok(vec![]);
        };
        let E::Lit(syn::ExprLit {
            lit: syn::Lit::Str(lit),
            ..
        }) = message
        else {
            return Err(format!("use {name}! with a literal message"));
        };
        let text = lit.value();
        let mut code = vec![];
        let mut aliases = BTreeMap::new();
        for (i, value) in values.iter().enumerate() {
            let input = if let E::Assign(a) = value {
                let key = path(&a.left)?;
                if aliases.insert(key.clone(), i).is_some() {
                    return Err(format!("duplicate format argument {key}"));
                }
                &*a.right
            } else if aliases.is_empty() {
                *value
            } else {
                return Err("positional arguments must precede named ones".into());
            };
            code.extend(self.expr(input, None)?.code);
            code.push(Step::Drop);
        }
        let mut unused = (0..values.len()).collect::<BTreeSet<_>>();
        let mut cursor = 0;
        let mut rest = text.as_str();
        while let Some(at) = rest.find(['{', '}']) {
            rest = &rest[at..];
            if rest.starts_with("{{") || rest.starts_with("}}") {
                rest = &rest[2..];
                continue;
            }
            let (field, next) = rest
                .strip_prefix('{')
                .and_then(|v| v.split_once('}'))
                .ok_or("unbalanced format placeholder")?;
            rest = next;
            let (key, fmt) = field.split_once(':').unwrap_or((field, ""));
            if fmt.contains(['{', '$', '*']) {
                return Err("use a fixed-width format placeholder".into());
            }
            let index = if key.is_empty() {
                cursor += 1;
                cursor - 1
            } else if let Ok(i) = key.parse::<usize>() {
                i
            } else if let Some(i) = aliases.get(key) {
                *i
            } else {
                if !self.names.contains_key(key) && !self.defs.constants.contains_key(key) {
                    return Err(format!("unknown format argument {key}"));
                }
                continue;
            };
            if index >= values.len() {
                return Err(format!("missing argument {index} for {name}!"));
            }
            unused.remove(&index);
        }
        if !unused.is_empty() {
            return Err(format!("unused format argument for {name}!"));
        }
        Ok(code)
    }

    pub(super) fn panic_value(&mut self, args: &[&E], hint: Option<&Ty>) -> Res<Expr> {
        let code = self.message("panic", args)?;
        let trap = Expr::call(
            Op::Assert,
            vec![Expr::literal(Ty::Bool, 0)],
            hint.cloned().unwrap_or(Ty::Void),
        );
        Ok(pattern::append(code, trap))
    }

    pub(super) fn assertion(&mut self, name: &str, test: Expr, args: &[&E]) -> Res<Expr> {
        let code = self.message(name, args)?;
        let condition = if code.is_empty() {
            test
        } else {
            expr::select(
                test,
                Expr::literal(Ty::Bool, 1),
                pattern::append(code, Expr::literal(Ty::Bool, 0)),
            )
        };
        Ok(Expr::call(Op::Assert, vec![condition], Ty::Void))
    }

    pub(super) fn compare_assertion(&mut self, name: &str, args: &[&E]) -> Res<Expr> {
        if args.len() < 2 {
            return Err(format!(
                "use {name}!(left, right) with an optional literal message"
            ));
        }
        let (left, right) = (args[0], args[1]);
        let test = if name.ends_with("_eq") {
            syn::parse_quote!((#left) == (#right))
        } else {
            syn::parse_quote!((#left) != (#right))
        };
        let test = self.expr(&test, Some(&Ty::Bool))?;
        self.assertion(name, test, &args[2..])
    }

    pub(super) fn debug_only(&self, name: &str, args: &[&E]) -> Res<Expr> {
        // Keep storage inference, temporary locals and method effects out of
        // the emitted program, including when an argument mutates state.
        let mut schema = self.schema.clone();
        let mut instances = self.instances.clone();
        let mut scope = Scope {
            instances: &mut instances,
            defs: self.defs,
            schema: &mut schema,
            env: self.env,
            associated: self.associated.clone(),
            handles: self.handles.clone(),
            local_keys: self.local_keys.clone(),
            digests: self.digests.clone(),
            inline_calls: self.inline_calls,
            inference: &mut self.inference.clone(),
            references: self.references.clone(),
            pointer_words: self.pointer_words.clone(),
            pointer_return: self.pointer_return,
            positions: self.positions.clone(),
            capacities: self.capacities.clone(),
            tree_sizes: self.tree_sizes.clone(),
            entries: self.entries.clone(),
            tuple_refs: self.tuple_refs.clone(),
            aliases: self.aliases.clone(),
            guards: self.guards.clone(),
            heap_repairs: self.heap_repairs.clone(),
            pin_views: self.pin_views.clone(),
            loaned: self.loaned.clone(),
            control: self.control.clone(),
            iterator_results: self.iterator_results.clone(),
            sig: self.sig,
            names: self.names.clone(),
            literals: self.literals.clone(),
            static_messages: self.static_messages.clone(),
            locals: self.locals.clone(),
            expanding: self.expanding.clone(),
            spec: self.spec,
            responses: self.responses.clone(),
            response_names: self.response_names.clone(),
            expanded_predicates: self.expanded_predicates.clone(),
            lemmas: self.lemmas.clone(),
            iteration: self.iteration.clone(),
        };
        match name {
            "log" => {
                self.require_env(args.first().copied())?;
                if !args.get(1).is_some_and(|arg| literal(arg)) {
                    return Err("use log!(&env, \"literal message\", values...)".into());
                }
                if args.len() > 2 {
                    self.service_receiver("Env", args[0])?;
                }
                for arg in &args[2..] {
                    let value = scope.expr(arg, None)?;
                    scope.convert_sdk(value, Ty::Val, false)?;
                }
            }
            "debug_assert" => {
                if args.is_empty() {
                    return Err(
                        "use debug_assert!(condition) with an optional literal message".into(),
                    );
                }
                scope.expr(args[0], Some(&Ty::Bool))?;
                scope.message(name, &args[1..])?;
            }
            _ => {
                scope.compare_assertion(name, args)?;
            }
        }
        Ok(Expr::void())
    }
}
