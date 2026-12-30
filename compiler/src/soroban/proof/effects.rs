//! Frame conditions are upper bounds. Authorizations, typed contract calls
//! and published events are ordered, exact traces on every successful path.
use super::*;

pub(super) fn label(rule: &Rule) -> String {
    let mut text = format!("Line {}   {} {{ {} }}", rule.line, rule.kind, rule.text);
    if let Some(site) = &rule.applied {
        text.push_str(&format!("\n    {site}"));
    }
    text
}

// A suggested frame must be valid in a specification. A body's local
// variables are out of scope there, so never guess an indexed key.
fn frame_hint(defs: &Defs, method: &str, key: &str) -> Option<String> {
    let slot = &defs.storage[key];
    if !slot.keys.is_empty() {
        return None;
    }
    match &slot.layout {
        KeyLayout::Declared => Some(key.into()),
        KeyLayout::Symbol(symbol) => {
            let domain = ["temporary", "persistent", "instance"][slot.domain as usize];
            let args = &defs.functions[method].args;
            for (id, (ty, expr)) in &defs.constants {
                if *ty != Ty::Symbol || args.iter().any(|(name, _)| name == id) {
                    continue;
                }
                if let syn::Expr::Macro(m) = expr {
                    if m.mac
                        .parse_body::<syn::LitStr>()
                        .is_ok_and(|s| s.value() == *symbol)
                    {
                        return Some(format!("{domain}[{id}]"));
                    }
                }
            }
            let literal = if symbol.len() <= 9 {
                "symbol_short"
            } else {
                "symbol"
            };
            Some(format!("{domain}[{literal}!({symbol:?})]"))
        }
        _ => None,
    }
}

// Ordinary frames allow the named key in the selected reads/modifies
// group. A keyed lifetime call pins the operation as well as its arguments.
pub(super) fn matches_frame(op: &Op, permission: &Op) -> bool {
    match (op, permission) {
        (Op::Storage(name, _), Op::Storage(key, access))
            if matches!(access.as_str(), "read" | "any") =>
        {
            name == key
        }
        _ => op == permission,
    }
}

fn permitted(op: &Op, args: &[Value], allowed: &Effect) -> Bool {
    if !matches_frame(op, &allowed.op) {
        return boolean(false);
    }
    match &allowed.op {
        Op::Storage(_, access) if access == "any" => return boolean(true),
        // A storage frame names just the key. A complete operation also
        // compares the threshold, extension period and any supplied limits.
        Op::Storage(_, access) if access == "read" => {}
        _ if args.len() != allowed.args.len() => return boolean(false),
        _ => {}
    }
    all(&args
        .iter()
        .zip(&allowed.args)
        .map(|(a, b)| {
            if a.ty == b.ty {
                a.eq(b)
            } else {
                boolean(false)
            }
        })
        .collect::<Vec<_>>())
}

impl Execution<'_> {
    // Index the declarations, even when an earlier call is skipped. A single
    // declaration can be implemented by distinct sites on different paths.
    // Compare their positions in the executed trace, as in check_effects.
    fn bind_response(&self, declaration: &Effect, position: &Int) -> Option<(Bool, Value)> {
        let mut index = Int::from(0);
        let mut choices = Vec::new();
        let mut result = None;
        let calls = self
            .effects
            .iter()
            .filter(|e| matches!(e.op, Op::External(_)));
        for (call, value) in calls.zip(&self.responses) {
            if call.op == declaration.op {
                let selected = all(&[call.active.clone(), index.eq(position)]).simplify();
                result = Some(match result {
                    None => value.clone(),
                    Some(previous) => Value::branch(&selected, value, &previous),
                });
                choices.push(selected);
            }
            index += call.active.ite(&Int::from(1), &Int::from(0));
        }
        // Even if a later call occupies the same position, a skipped
        // declaration has no response. check_effects also proves arguments.
        result.map(|v| {
            (
                all(&[declaration.active.clone(), any(&choices)]).simplify(),
                v,
            )
        })
    }

    fn confine(&mut self, rule: &Rule, success: &Bool) -> Res<()> {
        let mut bindings = vec![];
        for entry in &rule.effects {
            let active = if entry.when.is_empty() {
                boolean(true)
            } else {
                self.spec(&entry.when, Phase::Before)?.pop().unwrap().test()
            };
            let args = self.spec_on(&entry.args, Phase::Before, active.clone())?;
            bindings.push(Effect {
                prefix: 0,
                active,
                op: entry.op.clone(),
                args,
            });
        }
        for effect in &self.effects {
            let Op::Storage(key, _) = &effect.op else {
                continue;
            };
            if effect.op.category() != "modifies" {
                continue;
            }
            let allowed = bindings
                .iter()
                .filter(|b| matches!(&b.op,Op::Storage(k,_) if key == k))
                .map(|b| all(&[b.active.clone(), execute::same_key(&b.args, &effect.args)]))
                .collect::<Vec<_>>();
            if !allowed.is_empty() {
                self.obligations.push(Obligation {
                    origin: Origin::Rule(self.current_rule),
                    label: label(rule),
                    holds: all(&[success.clone(), effect.active.clone()]).implies(any(&allowed)),
                });
            }
        }
        Ok(())
    }

    pub(super) fn check_effects(&mut self) -> Res<()> {
        let success = all(&self.guards);
        let mut expected: BTreeMap<&str, Vec<Effect>> = BTreeMap::new();
        let mut labels = BTreeMap::new();
        let mut call_position = Int::from(0);
        let mut rejections = vec![];
        let mut cases = vec![];
        for (i, rule) in self.method.rules.iter().enumerate() {
            self.current_rule = i;
            let kind = rule.kind.as_str();
            match kind {
                "requires" => {
                    let v = self
                        .spec(&rule.condition, Phase::Precondition)?
                        .pop()
                        .unwrap();
                    self.premises.push(v.test());
                    self.equalities.extend(v.equalities());
                }
                "traps_if" => {
                    let v = self.spec(&rule.condition, Phase::Before)?.pop().unwrap();
                    self.obligations.push(Obligation {
                        origin: Origin::Rule(i),
                        label: label(rule),
                        holds: success.implies(v.test().not()),
                    });
                }
                "ensures" => {}
                "confines" => self.confine(rule, &success)?,
                "rejects" => self.rejections(rule, &mut rejections)?,
                "cover" => {
                    // A case asks whether a *defined* observation can hold.
                    // Include branch, response and arithmetic guards locally.
                    // They cannot remove inputs from a universal obligation.
                    let prior = self.obligations.len();
                    let condition = self.spec(&rule.condition, Phase::Case)?.pop().unwrap();
                    let mut defined: Vec<_> =
                        self.obligations.drain(prior..).map(|q| q.holds).collect();
                    defined.push(condition.test());
                    if let Some(Expected {
                        op: Op::Guard(Some(code), _),
                        ..
                    }) = rule.effects.first()
                    {
                        // A refused call lives outside the success precondition.
                        // The same model must exhibit its first observable code.
                        defined.push(self.first_error(*code));
                        self.witnesses.push((label(rule), all(&defined)));
                    } else {
                        cases.push((label(rule), all(&defined)));
                    }
                }
                _ => {
                    // A trace is ordered across declarations and applications.
                    // Its failure cannot be attributed to the final row alone.
                    let text = labels.entry(kind).or_insert_with(String::new);
                    if !text.is_empty() {
                        text.push_str("\n    ");
                    }
                    text.push_str(&label(rule));
                    let target = expected.entry(kind).or_default();
                    for limit in &rule.limits {
                        let ok = self.spec(limit, Phase::Before)?.pop().unwrap().test();
                        self.obligations.push(Obligation {
                            origin: Origin::Rule(i),
                            label: format!("{} exceeds the stated bound", label(rule)),
                            holds: success.implies(ok),
                        });
                    }
                    for entry in &rule.effects {
                        let active = if entry.when.is_empty() {
                            boolean(true)
                        } else {
                            self.spec(&entry.when, Phase::Before)?.pop().unwrap().test()
                        };
                        let args = self.spec_on(&entry.args, Phase::Before, active.clone())?;
                        let effect = Effect {
                            prefix: 0,
                            active,
                            op: entry.op.clone(),
                            args,
                        };
                        if kind == "calls" {
                            let response = self.bind_response(&effect, &call_position);
                            self.declared_responses.push(response);
                            call_position += effect.active.ite(&Int::from(1), &Int::from(0));
                        }
                        target.push(effect);
                    }
                }
            }
        }
        let pre = all(&self.premises);
        self.success_cases = self.witnesses.len()..self.witnesses.len() + cases.len();
        for (name, predicate) in cases {
            self.witnesses
                .push((name, all(&[pre.clone(), success.clone(), predicate])));
        }
        if !rejections.is_empty() && !self.premises.is_empty() {
            self.obligations.push(Obligation {
                origin: Origin::Group("rejects"),
                label: "requires and rejects must account for every input".into(),
                holds: any(&[pre.clone(), any(&rejections)]),
            });
        }
        if !self.premises.is_empty() {
            self.obligations.push(Obligation {
                origin: Origin::Group("requires"),
                label: self
                    .method
                    .rules
                    .iter()
                    .filter(|r| r.kind == "requires" && r.applied.is_some())
                    .fold(
                        "a local guard or checked operation fails under the stated preconditions"
                            .into(),
                        |mut text: String, rule| {
                            text.push_str(&format!("\n    {}", label(rule)));
                            text
                        },
                    ),
                holds: pre.implies(&success),
            });
        }
        for (i, rule) in self
            .method
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.kind == "ensures")
        {
            self.current_rule = i;
            let v = self.spec(&rule.condition, Phase::After)?.pop().unwrap();
            self.obligations.push(Obligation {
                origin: Origin::Rule(i),
                label: label(rule),
                holds: all(&[pre.clone(), success.clone()]).implies(v.test()),
            });
            self.claims.push(v);
        }
        let mut prior = vec![];
        for e in &self.effects {
            let group = e.op.category();
            if matches!(group, "requires_auth" | "validates") {
                self.obligations.push(Obligation {
                    origin: Origin::Group(group),
                    label: "authorization must precede writes, events and external calls".into(),
                    holds: all(&[success.clone(), e.active.clone()]).implies(any(&prior).not()),
                });
            } else if group != "reads" {
                prior.push(e.active.clone())
            }
            if matches!(group, "modifies" | "reads" | "uses") {
                if group == "reads" && !expected.contains_key(group) {
                    continue;
                }
                let allowed = expected
                    .get(group)
                    .into_iter()
                    .chain(expected.get("renews").filter(|_| e.op.renewal()))
                    .flatten()
                    .map(|a| {
                        let matched = if group == "uses" && a.args.is_empty() {
                            boolean(a.op == e.op)
                        } else {
                            permitted(&e.op, &e.args, a)
                        };
                        all(&[a.active.clone(), matched])
                    })
                    .collect::<Vec<_>>();
                let scope = if e.op.renewal() && expected.contains_key("renews") {
                    "renews"
                } else {
                    group
                };
                let mut reason = labels.get(scope).cloned().unwrap_or_else(|| {
                    if !self.program.defs.contracts.is_empty() {
                        format!("Missing {group} rule")
                    } else {
                        format!("undeclared {group} effect")
                    }
                });
                if let Op::Storage(key, op) = &e.op {
                    let name = self.storage_label(key);
                    if matches!(op.as_str(), "extend_ttl" | "extend_ttl_v2") {
                        let operation = if op == "extend_ttl" {
                            "extend_ttl"
                        } else {
                            "extend_ttl_with_limits"
                        };
                        reason.push_str(&format!("\n    Unexpected lifetime extension of '{name}'. Check the key and arguments to {operation} in {scope}."));
                    } else {
                        let what = if group == "reads" {
                            "read of"
                        } else {
                            "write to"
                        };
                        reason.push_str(&format!("\n    Unexpected {what} '{name}'."));
                        if !labels.contains_key(group) {
                            if let Some(entry) =
                                frame_hint(&self.program.defs, &self.method.name, key)
                            {
                                reason.push_str(&format!(
                                    " Declare {group} {{ {entry} }} if intended."
                                ));
                            }
                        }
                    }
                }
                self.obligations.push(Obligation {
                    origin: Origin::Group(group),
                    label: reason,
                    holds: all(&[success.clone(), e.active.clone()]).implies(any(&allowed)),
                });
            }
        }
        for group in [
            "requires_auth",
            "calls",
            "emits",
            "validates",
            "authorizes",
            "renews",
        ] {
            if group == "renews" && !expected.contains_key(group) {
                continue;
            }
            let declared = expected.get(group).map(Vec::as_slice).unwrap_or_default();
            // Only enabled declarations occupy a position. Match actual and
            // expected effects at the same position even when guards differ.
            let mut size = Int::from(0);
            let mut positions = Vec::new();
            for item in declared {
                positions.push(size.clone());
                size += item.active.ite(&Int::from(1), &Int::from(0));
            }
            let mut index = Int::from(0);
            let mut checks = vec![];
            for actual in self
                .effects
                .iter()
                .filter(|e| e.op.category() == group || (group == "renews" && e.op.renewal()))
            {
                let options = declared
                    .iter()
                    .enumerate()
                    .map(|(pos, item)| {
                        all(&[
                            item.active.clone(),
                            index.eq(&positions[pos]),
                            permitted(&actual.op, &actual.args, item),
                        ])
                    })
                    .collect::<Vec<_>>();
                checks.push(actual.active.implies(any(&options)));
                index += actual.active.ite(&Int::from(1), &Int::from(0));
            }
            checks.push(index.eq(&size));
            let mut reason = labels
                .get(group)
                .cloned()
                .unwrap_or_else(|| format!("undeclared {group} effect"));
            if self.method.rules.iter().filter(|r| r.kind == group).count() > 1 {
                reason = format!(
                    "The ordered {group} trace must match these rules together.\n    {reason}"
                );
            }
            if group == "emits"
                && self.method.rules.iter().any(|rule| {
                    rule.kind == group
                        && rule.effects.len() == 1
                        && matches!(&*rule.effects[0].args, [Step::Result])
                })
            {
                reason.push_str("\n    The event must carry the returned value.");
            }
            self.obligations.push(Obligation {
                origin: Origin::Group(group),
                label: reason,
                holds: success.implies(all(&checks)),
            });
        }
        Ok(())
    }
}
