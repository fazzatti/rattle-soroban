//! Bind checked values, never source text. A group can see its own arguments,
//! module declarations and the method's proof context, but no caller locals.
use super::*;

fn reference(entries: &[E]) -> Res<(String, Vec<&E>)> {
    let usage = "use apply { NAME } or apply { name(argument, ...) }";
    let (name, args) = match entries {
        [E::Call(call)] => (&*call.func, call.args.iter().collect()),
        [name] => (name, vec![]),
        _ => return Err(usage.into()),
    };
    match name {
        E::Path(p) if p.qself.is_none() => {
            let id = path(name).map_err(|_| usage)?;
            if p.path.get_ident().is_none() && !id.starts_with("rattle::proof::") {
                return Err(usage.into());
            }
            Ok((id, args))
        }
        _ => Err(usage.into()),
    }
}

impl Scope<'_> {
    pub(super) fn apply(
        &mut self,
        (word, entries): &parse::Clause,
        frames: &mut BTreeSet<String>,
        rules: &mut Vec<Rule>,
    ) -> Res<()> {
        let line = word.span().start().line;
        let (id, args) = reference(entries).map_err(|e| format!("line {line}: {e}"))?;
        if let Some(law) = id.strip_prefix("rattle::proof::") {
            return self
                .library(word, law, &args, frames, rules)
                .map_err(|e| format!("line {line}: {law}: {e}"));
        }
        let group = self
            .defs
            .groups
            .get(&id)
            .ok_or_else(|| format!("line {line}: unknown conditions group {id}"))?;
        let origin = format!("{id} (defined on line {})", group.line);
        count(&origin, args.len(), group.parameters.len())
            .map_err(|e| format!("line {line}: {e}"))?;
        let mut names = BTreeMap::new();
        let mut literals = BTreeMap::new();
        let mut bindings = vec![];
        for ((param, ty), arg) in group.parameters.iter().zip(args) {
            // Evaluate argument names in the caller first, including when
            // two parameters are swapped. Arbitrary expressions could trap,
            // have effects or change meaning across old() and post-state.
            let allowed = match arg {
                E::Path(p) => p.path.get_ident().is_some_and(|ident| {
                    let key = ident.to_string();
                    self.names.contains_key(&key) || self.defs.constants.contains_key(&key)
                }),
                E::Lit(_) => true,
                E::Unary(u) => matches!(u.op, syn::UnOp::Neg(_)) && matches!(*u.expr, E::Lit(_)),
                _ => false,
            };
            if !allowed {
                return Err(format!("line {line}: pass a method parameter, constant or literal for {param} in {origin}"));
            }
            let actual = rules::spelling(arg);
            if &actual != param {
                bindings.push(format!("{param} = {actual}"));
            }
            let value = self.expr(arg, Some(ty)).map_err(|e| {
                format!("line {line}: argument {param} in {origin} has the wrong value ({e})")
            })?;
            if let [Step::Get(slot)] = value.code.as_slice() {
                names.insert(param.clone(), (*slot, false));
            } else {
                literals.insert(param.clone(), value);
            }
        }
        let call = rules::spelling(&entries[0]);
        let site = format!("{call} applied on line {line}");
        let saved = std::mem::replace(&mut self.names, names);
        let env = self.env;
        self.env = env.map(|_| "env");
        self.literals = literals;
        let first = rules.len();
        for clause in &group.rules {
            if clause.0 == "apply" {
                let (law, actual) = reference(&clause.1)?;
                let base = rules.len();
                self.library(
                    &clause.0,
                    &law["rattle::proof::".len()..],
                    &actual,
                    frames,
                    rules,
                )
                .map_err(|e| {
                    format!("line {}: {law}: {e} ({site})", clause.0.span().start().line)
                })?;
                for rule in &mut rules[base..] {
                    rule.applied = Some(format!("{site} · {}", rule.applied.as_ref().unwrap()));
                }
                continue;
            }
            let rule = self.rule(clause, frames, Some(site.clone())).map_err(|e| {
                if e.starts_with("line ") {
                    format!("{e} ({site})")
                } else {
                    format!("line {}: {e} ({site})", clause.0.span().start().line)
                }
            })?;
            rules.push(rule);
        }
        for rule in &mut rules[first..] {
            rule.bindings.clone_from(&bindings);
        }
        self.literals.clear();
        self.env = env;
        self.names = saved;
        Ok(())
    }
}
