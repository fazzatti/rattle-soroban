use super::*;
use quote::ToTokens;

// A view may use temporaries, but cannot depend on the host's current
// authorization state, randomness or external calls. Every view is checked
// at declaration, including views referenced only in specifications.
pub(super) fn pure(
    code: &[Step],
    defs: &Defs,
    allow_result: bool,
    protected: Option<usize>,
) -> bool {
    code.iter().all(|step| match step {
        Step::Call(c) => match &c.op {
            Op::Storage(_, op) => matches!(
                op.as_str(),
                "read" | "get" | "lookup" | "has" | "get_or" | "any" | "live_until"
            ),
            Op::Host(id) | Op::ExplicitHost(id) => {
                host::observer(id)
                    || matches!(
                        id.as_str(),
                        "get_current_contract_address"
                            | "get_ledger_timestamp"
                            | "get_ledger_sequence"
                            | "get_ledger_version"
                            | "get_ledger_network_id"
                            | "get_max_live_until_ledger"
                    )
            }
            Op::External(_) | Op::Event(_) | Op::Publish | Op::Guard(..) | Op::Assert => false,
            _ => true,
        },
        Step::Get(_) => true,
        // A pure combinator may evaluate an input once in a scratch slot.
        // Its private frame never replaces an argument or reaches the guest.
        Step::Set(slot) => protected.is_none_or(|n| *slot as usize >= n),
        Step::Drop | Step::Return | Step::Leave(_) => protected.is_none(),
        Step::Block(body) => pure(body, defs, allow_result, protected),
        Step::Invoke(id) => defs.views.contains(id),
        Step::Result | Step::Response(_) => allow_result,
        Step::Old(inner) => pure(inner, defs, false, protected),
        Step::If(a, b) | Step::Bounded(a, b, _) => {
            pure(a, defs, allow_result, protected) && pure(b, defs, allow_result, protected)
        }
        Step::While(..) => false,
    })
}

impl Scope<'_> {
    fn frame(&mut self, e: &E) -> Res<Expr> {
        if let E::Index(ix) = e {
            if let Some(domain) = self.domain(ix) {
                return self.sdk_frame(domain, &ix.index);
            }
        }
        let (key, index) = match e {
            E::Index(ix) => (path(&ix.expr)?, Some(&ix.index)),
            _ => (path(e)?, None),
        };
        let (key, slot) = self
            .slot_info(&key)
            .ok_or_else(|| format!("unknown storage {key}"))?;
        if let Some(index) = index {
            let [ty] = slot.keys.as_slice() else {
                return Err("index requires a Table".into());
            };
            let ty = ty.clone();
            let value = slot.value.clone();
            let expr = self.expr(index, Some(&ty))?.expect(&ty)?;
            return Ok(Expr::call(
                Op::Storage(key, "read".into()),
                vec![expr],
                value,
            ));
        }
        Ok(Expr::call(
            Op::Storage(key, "any".into()),
            vec![],
            slot.value.clone(),
        ))
    }

    // Only the slot spelling needs special handling. Ordinary SDK and
    // table calls go through expression checking and the same trace check.
    fn indexed_renewal(&mut self, call: &syn::ExprMethodCall) -> Res<Option<Expr>> {
        let E::Index(ix) = &*call.receiver else {
            return Ok(None);
        };
        let table = path(&ix.expr)?;
        if self.slot_info(&table).is_none() {
            return Ok(None);
        }
        let op = if call.method == "extend_ttl" {
            "extend_ttl"
        } else if call.method == "extend_ttl_with_limits" {
            "extend_ttl_v2"
        } else {
            return Ok(None);
        };
        let mut args = vec![&*ix.index];
        args.extend(&call.args);
        self.slot(&table, op, args).map(Some)
    }

    fn effect(&mut self, rule: &mut Rule, label: &str, when: &Code, e: &E) -> Res<()> {
        let kind = rule.kind.as_str();
        let mut reply = None;
        let e = match e {
            E::Assign(binding) if kind == "calls" => {
                let name = path(&binding.left)?;
                if name.contains("::")
                    || self
                        .response_names
                        .insert(name.clone(), self.responses.len())
                        .is_some()
                {
                    return Err(format!("{label}: expected a unique call label, got {name}"));
                }
                reply = Some(name);
                &*binding.right
            }
            _ => e,
        };
        let mut v = match (kind, e) {
            ("modifies" | "renews", E::MethodCall(call)) => {
                let operation = match self.indexed_renewal(call)? {
                    Some(op) => op,
                    None => self.expr(e, None)?,
                };
                if !matches!(operation.code.last(), Some(Step::Call(Call {
                    op: Op::Storage(_, op), ..
                })) if matches!(op.as_str(), "extend_ttl" | "extend_ttl_v2"))
                {
                    return Err(format!("{label} expects a storage key or a keyed lifetime extension. Declare instance lifetime under the `uses` rule."));
                }
                operation
            }
            ("renews", _) => return Err(format!("{label} expects a keyed lifetime extension")),
            ("reads" | "modifies", _) => self.frame(e)?,
            ("requires_auth", _) => {
                let v = self.expr(e, None)?;
                if matches!(v.code.last(),Some(Step::Call(Call{op:Op::Host(id),..})) if id=="require_auth_for_args")
                {
                    v
                } else {
                    Expr::call(
                        Op::Host("require_auth".into()),
                        vec![v.expect(&Ty::Address)?],
                        Ty::Void,
                    )
                }
            }
            ("uses", _) => {
                if let Ok(id) = path(e) {
                    host::get(&id)?;
                    Expr::call(Op::Host(id), vec![], Ty::Void)
                } else {
                    self.expr(e, None)?
                }
            }
            _ => self.expr(e, None)?,
        };

        let Some(Step::Call(c)) = v.code.pop() else {
            return Err(format!("{label} expects a call"));
        };
        let effect = c.op.into_effect();
        let op = &effect;
        match kind {
            "calls" | "emits" if op.category() != kind => {
                return Err(format!("{label} expects an event or a contract call"))
            }
            "validates" if op.category() != "validates" => {
                return Err(format!("{label} expects a signature verification call"))
            }
            "authorizes" if op.category() != "authorizes" => {
                return Err(format!(
                    "{label} expects a contract or account authorization"
                ))
            }
            "uses" if !matches!(op, Op::Host(_)) => {
                return Err(format!("{label} expects a host function"))
            }
            _ => {}
        }

        if !pure(
            &v.code,
            self.defs,
            matches!(kind, "emits" | "calls"),
            Some(self.sig.args.len()),
        ) {
            return Err(format!("{label} expects a pure specification expression"));
        }
        if kind == "calls" {
            self.responses.push(v.ty);
        }
        rule.effects.push(Expected {
            reply,
            when: when.clone(),
            op: effect,
            args: v.code,
        });
        Ok(())
    }

    fn group(&mut self, rule: &mut Rule, label: &str, when: &Code, body: &syn::Block) -> Res<()> {
        if body.stmts.is_empty() {
            return Err(format!("{label} needs an effect inside the block"));
        }
        for stmt in &body.stmts {
            let syn::Stmt::Expr(item, _) = stmt else {
                return Err(format!("{label} expects effects, without local bindings"));
            };
            self.effect(rule, label, when, item)?;
        }
        Ok(())
    }

    fn range(&mut self, f: &syn::ExprForLoop, label: &str) -> Res<(String, Expr, u32)> {
        let (
            syn::Pat::Ident(i),
            E::Range(syn::ExprRange {
                start: Some(zero),
                end: Some(end),
                limits: syn::RangeLimits::HalfOpen(_),
                ..
            }),
        ) = (&*f.pat, &*f.expr)
        else {
            return Err(format!("{label} expects for i in 0..count"));
        };
        let name = i.ident.to_string();
        if unsigned(zero)? != 0
            || f.label.is_some()
            || i.mutability.is_some()
            || i.by_ref.is_some()
            || i.subpat.is_some()
            || name == "result"
            || self.names.contains_key(&name)
            || self.literals.contains_key(&name)
            || self.defs.storage.contains_key(&name)
            || self.defs.constants.contains_key(&name)
        {
            return Err(format!("{label} needs a fresh index starting at zero"));
        }
        let bound = expr::loop_bound(&f.attrs)?
            .filter(|n| *n > 0)
            .ok_or("specification loops need a positive #[bounded(N)]")?;
        let n = self.expr(end, Some(&Ty::U32))?;
        if !pure(&n.code, self.defs, false, Some(self.sig.args.len())) {
            return Err(format!("{label} needs a pure effect count"));
        }
        Ok((name, n, bound))
    }

    // A bounded postcondition is a finite conjunction with an explicit
    // size check. Inactive iterations never evaluate their subscripts.
    fn predicate(&mut self, e: &E, label: &str) -> Res<Expr> {
        let E::ForLoop(f) = e else {
            return self.expr(e, Some(&Ty::Bool));
        };
        let (name, n, bound) = self.range(f, label)?;
        let [syn::Stmt::Expr(item, None)] = f.body.stmts.as_slice() else {
            return Err(format!("{label} expects one predicate per item"));
        };
        let mut all = self.arithmetic("<=", n.clone(), Expr::literal(Ty::U32, bound))?;
        for index in 0..bound {
            self.iteration = Some((name.clone(), index));
            let active = self.arithmetic("<", Expr::literal(Ty::U32, index), n.clone())?;
            let test = self.expr(item, Some(&Ty::Bool))?;
            let verified = expr::branch(active, test, Expr::literal(Ty::Bool, 1))?;
            all = self.arithmetic("&&", all, verified)?;
        }
        self.iteration = None;
        Ok(all)
    }

    fn effects(&mut self, rule: &mut Rule, label: &str, e: &E) -> Res<()> {
        match e {
            E::If(branch) => {
                if branch.else_branch.is_some() {
                    return Err(format!("{label} uses a separate if for each condition"));
                }
                let cond = self.expr(&branch.cond, Some(&Ty::Bool))?;
                let allow_output = matches!(rule.kind.as_str(), "calls" | "emits");
                if !pure(
                    &cond.code,
                    self.defs,
                    allow_output,
                    Some(self.sig.args.len()),
                ) {
                    return Err(format!("{label} needs a pure effect condition"));
                }
                self.group(rule, label, &cond.code, &branch.then_branch)
            }
            E::ForLoop(f) => {
                let (name, n, bound) = self.range(f, label)?;
                rule.limits.push(
                    self.arithmetic("<=", n.clone(), Expr::literal(Ty::U32, bound))?
                        .code,
                );
                for index in 0..bound {
                    let condition =
                        self.arithmetic("<", Expr::literal(Ty::U32, index), n.clone())?;
                    self.iteration = Some((name.clone(), index));
                    self.group(rule, label, &condition.code, &f.body)?;
                }
                self.iteration = None;
                Ok(())
            }
            _ => self.effect(rule, label, &vec![], e),
        }
    }

    pub(super) fn rules(&mut self, f: &parse::Body) -> Res<Vec<Rule>> {
        if !f.public && !f.rules.is_empty() {
            return Err("place obligations on the public entry that calls this helper".into());
        }
        let mut rules = vec![];
        let mut frames = BTreeSet::new();
        let base = self.locals.len();
        self.response_names.clear();
        for clause in &f.rules {
            if clause.0 == "apply" {
                self.apply(clause, &mut frames, &mut rules)?;
            } else {
                rules.push(self.rule(clause, &mut frames, None)?);
            }
        }
        if frames.contains("renews")
            && rules.iter().any(|rule| {
                rule.kind == "modifies" && rule.effects.iter().any(|effect| effect.op.renewal())
            })
        {
            return Err("list keyed lifetime extensions in renews or modifies, not both".into());
        }
        // Local slots introduced by callbacks and value observers belong
        // only to the proof. Do not perturb actual Wasm local numbering,
        // including the index of an independent per-item proof.
        self.locals.truncate(base);
        self.references.retain(|i, _| (*i as usize) < base);
        // Only local reference bindings have a captured origin. A
        // method parameter and the optional per-item index start empty.
        self.positions.clear();
        // Only local temporaries carry pair depths and key discriminants.
        // Neither an argument nor an item index has one before the body.
        self.tuple_refs.clear();
        self.local_keys.clear();
        self.digests.retain(|i, _| (*i as usize) < base);
        Ok(rules)
    }

    pub(super) fn rule(
        &mut self,
        (word, entries): &parse::Clause,
        frames: &mut BTreeSet<String>,
        applied: Option<String>,
    ) -> Res<Rule> {
        rule_shape(word, entries, frames)?;
        let kind = word.to_string();
        let line = word.span().start().line;
        let label = format!("line {line}: {kind}");
        let text = entries.iter().map(spelling).collect::<Vec<_>>().join(", ");
        let mut rule = Rule {
            kind,
            line,
            text,
            applied,
            bindings: vec![],
            expansions: vec![],
            lemmas: BTreeSet::new(),
            condition: vec![],
            effects: vec![],
            limits: vec![],
        };
        if rule.kind == "rejects" {
            for case in entries {
                // The parser constructs a pair for each guard => contract error.
                let E::Tuple(pair) = case else { unreachable!() };
                let guard = self.predicate(&pair.elems[0], &label)?;
                let (condition, error) = (&pair.elems[0], &pair.elems[1]);
                self.expanded_predicates
                    .push(generated(quote::quote!(#condition => #error)));
                if !pure(&guard.code, self.defs, false, Some(self.sig.args.len())) {
                    return Err(format!("{label} expects a pure entry-state predicate"));
                }
                rule.effects.push(Expected {
                    reply: None,
                    when: guard.code,
                    op: self.error(&pair.elems[1])?,
                    args: vec![],
                });
            }
        } else if matches!(
            rule.kind.as_str(),
            "ensures" | "requires" | "traps_if" | "cover"
        ) {
            let mut condition = &entries[0];
            if rule.kind == "cover" {
                if let E::Assign(case) = condition {
                    let id = path(&case.left)?;
                    if id.contains("::") || !frames.insert(format!("cover:{id}")) {
                        return Err(format!("{label} expects a unique case name, found {id}"));
                    }
                    condition = &case.right;
                    rule.text = format!("{id}: {}", spelling(condition));
                    if let E::Tuple(pair) = condition {
                        count(&label, pair.elems.len(), 2)?;
                        let error = &pair.elems[1];
                        condition = &pair.elems[0];
                        rule.text = format!("{id}: {} => {}", spelling(condition), spelling(error));
                        rule.effects.push(Expected {
                            reply: None,
                            when: vec![],
                            op: self.error(error)?,
                            args: vec![],
                        });
                    }
                }
            }
            let v = self.predicate(condition, &label)?;
            if !pure(
                &v.code,
                self.defs,
                matches!(rule.kind.as_str(), "ensures" | "cover") && rule.effects.is_empty(),
                Some(self.sig.args.len()),
            ) {
                return Err(format!("{label} expects a pure specification expression"));
            }
            rule.condition = v.code;
        } else {
            for e in entries {
                self.effects(&mut rule, &label, e)?;
            }
        }
        rule.expansions = std::mem::take(&mut self.expanded_predicates);
        if rule.kind == "rejects" {
            rule.text = rule
                .expansions
                .iter()
                .filter(|line| line.contains("=>"))
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
        }
        rule.lemmas = std::mem::take(&mut self.lemmas);
        Ok(rule)
    }
}

// Format generated terms only. Token boundaries keep quoted text intact.
// This is display text and never re-enters the compiler or a proof query.
pub(super) fn generated(term: impl ToTokens) -> String {
    use rustc_lexer::{tokenize, TokenKind};
    let text = term.to_token_stream().to_string();
    let mut out = String::new();
    let mut offset = 0;
    let mut space = false;
    let mut previous = "";
    let mut identifier = false;
    for token in tokenize(&text) {
        let end = offset + token.len;
        let word = &text[offset..end];
        offset = end;
        if token.kind == TokenKind::Whitespace {
            space = true;
            continue;
        }
        let tight = matches!(word, "." | "," | ":")
            || matches!(previous, "." | ":" | "!")
            || (identifier && matches!(word, "[" | "(") && !matches!(previous, "if" | "else"));
        if space && !tight {
            out.push(' ');
        }
        out.push_str(word);
        space = false;
        previous = word;
        identifier = matches!(token.kind, TokenKind::Ident | TokenKind::RawIdent);
    }
    out
}

// Keep the author's spelling, including dotted paths, subscripts and spaces
// in string literals, in both rule labels and application sites.
pub(super) fn spelling(e: &E) -> String {
    e.span()
        .source_text()
        .unwrap_or(e.to_token_stream().to_string())
}

// Check declarations even if no method applies them. Recheck in the caller's
// frame set so grouping cannot silently widen a reads, modifies or uses rule.
pub(in crate::soroban) fn rule_shape(
    word: &syn::Ident,
    entries: &[E],
    frames: &mut BTreeSet<String>,
) -> Res<()> {
    let kind = word.to_string();
    let line = word.span().start().line;
    let label = format!("line {line}: {kind}");
    match kind.as_str() {
        "reads" | "modifies" | "uses" | "renews" if frames.insert(kind.clone()) => Ok(()),
        "ensures" | "requires" | "traps_if" | "cover" => count(&label, entries.len(), 1),
        "requires_auth" | "calls" | "emits" | "validates" | "authorizes" | "rejects"
            if !entries.is_empty() =>
        {
            Ok(())
        }
        _ => Err(format!("{label} is unknown, empty or repeated")),
    }
}
