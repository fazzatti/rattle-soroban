//! Induction over actual decoded writes. The base is an empty installation.
//! Subsequent successful calls (including each loop step) must preserve each
//! law, even outside the domain of an author's local 'requires'. A failed
//! frame commits no storage. No guest ever enumerates a ledger table.
mod enumeration;

use super::*;
use crate::soroban::invariant::Law;

struct Cell {
    has: Bool,
    raw: Int,
}

impl Cell {
    fn number(&self) -> Int {
        self.has.ite(&self.raw, &Int::from(0))
    }
}

// Facts local to the inductive step must never restrict the independent
// method postconditions. Each law uses only its own induction hypothesis.
struct State<'a> {
    defs: &'a Defs,
    effects: &'a [Effect],
    base: bool,
    before: Vec<Bool>,
    after: Vec<Bool>,
}

fn changes<'a>(effects: &'a [Effect], slot: &'a str) -> impl Iterator<Item = &'a Effect> {
    effects.iter().filter(move |effect|
        matches!(&effect.op, Op::Storage(key, op) if key == slot && matches!(op.as_str(), "set" | "remove")))
}

impl State<'_> {
    fn cell(&mut self, key: &str, index: &[Value], post: bool) -> Cell {
        let ty = &self.defs.storage[key].value;
        let present = Value::atom(Ty::Bool, function(&format!("has_{key}"), index));
        let value = Value::atom(ty.clone(), function(&format!("initial_{key}"), index));
        self.before.push(math::range(&present).unwrap());
        self.before.extend(math::range(&value));
        let mut cell = Cell {
            has: present.test(),
            raw: value.raw,
        };
        if self.base {
            self.before.push(cell.has.not());
        }
        if post {
            for change in changes(self.effects, key) {
                let hit = all(&[
                    change.active.clone(),
                    execute::same_key(index, &change.args),
                ]);
                let set = change.args.get(index.len());
                cell.has = hit.ite(&boolean(set.is_some()), &cell.has);
                if let Some(value) = set {
                    cell.raw = hit.ite(&value.raw, &cell.raw);
                }
            }
        }
        cell
    }

    fn delta(&mut self, key: &str, index: &[Value]) -> Int {
        self.cell(key, index, true).number() - self.cell(key, index, false).number()
    }

    // Every nonzero difference has a concrete store/remove site. Count
    // the final value minus the initial one once per distinct ledger key.
    // This also handles two different input words denoting the same address.
    fn sum_delta(&mut self, balances: &str) -> Int {
        let mut sum = Int::from(0);
        let mut seen: Vec<&[Value]> = vec![];
        for write in changes(self.effects, balances) {
            let key = &write.args[..1];
            let alias = any(&seen
                .iter()
                .map(|s| execute::same_key(s, key))
                .collect::<Vec<_>>());
            sum += alias.ite(&Int::from(0), &self.delta(balances, key));
            seen.push(key);
        }
        sum
    }

    fn bounds(&mut self, table: &str, upper: Option<&str>) {
        // The only keys with a possibly different truth value occur in
        // one of these write sets. Missing numeric entries read as zero.
        let effects = self.effects;
        for write in
            changes(effects, table).chain(upper.into_iter().flat_map(|u| changes(effects, u)))
        {
            let key = &write.args[..1];
            for post in [false, true] {
                let x = self.cell(table, key, post).number();
                let mut checks = vec![x.ge(0)];
                if let Some(upper) = upper {
                    checks.push(x.le(self.cell(upper, key, post).number()));
                }
                if post {
                    self.after.extend(checks);
                } else if !self.base {
                    self.before.extend(checks);
                }
            }
        }
    }

    fn check(&mut self, law: &Law) {
        match law {
            Law::Supply { total, balances } => {
                let equal = self.delta(total, &[]).eq(self.sum_delta(balances));
                self.after.push(equal);
            }
            Law::Fixed {
                balances,
                burn,
                field,
                issued,
            } => {
                // The history variable is determined by actual committed
                // events. It is never chosen by a solver or a contract.
                let mut destroyed = Int::from(0);
                for event in self.effects {
                    if matches!(&event.op, Op::Event(id) if id == burn) {
                        let n = &event.args[*field].raw;
                        self.after.push(event.active.implies(n.ge(0)));
                        destroyed += event.active.ite(n, &Int::from(0));
                    }
                }
                let issuance = if self.base { *issued } else { 0 };
                let delta = self.sum_delta(balances);
                self.after
                    .push((delta + destroyed).eq(issuance.to_string().parse::<Int>().unwrap()));
            }
            Law::Bounds { value, upper } => self.bounds(value, upper.as_deref()),
            Law::Paired { amount, deadline } => {
                // No untouched key can become a partial grant. Check both
                // directions even when either field is explicitly zero.
                let effects = self.effects;
                for write in changes(effects, amount).chain(changes(effects, deadline)) {
                    let key = &write.args[..1];
                    for post in [false, true] {
                        let a = self.cell(amount, key, post);
                        let d = self.cell(deadline, key, post);
                        let same = a.has.eq(&d.has);
                        if post {
                            self.after.push(same);
                        } else if !self.base {
                            self.before.push(same);
                        }
                    }
                }
            }
            Law::Enumeration(tables) => self.enumeration(tables),
        }
    }
}

impl Execution<'_> {
    pub(super) fn check_invariants(&mut self) -> Res<()> {
        if self.program.defs.invariants.is_empty() {
            return Ok(());
        }
        let base = self.method.name == "__constructor" && self.item.is_none();
        if self.effects.iter().any(|e| {
            matches!(&e.op, Op::Host(h) if matches!(h.as_str(),
            "update_current_contract_wasm" | "put_contract_data" | "del_contract_data"))
        }) {
            return Err(format!(
                "{}: an upgrade or untyped host writer prevents invariant closure",
                self.method.name
            ));
        }
        let mut hypotheses = vec![];
        for claim in &self.program.defs.invariants {
            let mut state = State {
                defs: &self.program.defs,
                effects: &self.effects,
                base,
                before: vec![],
                after: vec![],
            };
            state.check(&claim.law);
            let before = all(&state.before);
            let step = if base { "establish" } else { "preserve" };
            self.obligations.push(Obligation {
                origin: Origin::Group("invariant"),
                label: format!(
                    "line {}: cannot {step} invariant {{ {} }}",
                    claim.line, claim.text
                ),
                holds: all(&[all(&self.guards), before.clone()]).implies(all(&state.after)),
            });
            hypotheses.push(before);
        }
        if base {
            // A constructor that only succeeds on pre-existing records
            // cannot establish an invariant for a new deployment.
            for effect in &self.effects {
                if let Op::Storage(key, _) = &effect.op {
                    let width = self.program.defs.storage[key].keys.len();
                    hypotheses.push(function(&format!("has_{key}"), &effect.args[..width]).eq(0));
                }
            }
        }
        hypotheses.push(all(&self.guards));
        hypotheses.push(all(&self.premises));
        self.witnesses
            .push(("invariant entry state".into(), all(&hypotheses)));
        Ok(())
    }
}
