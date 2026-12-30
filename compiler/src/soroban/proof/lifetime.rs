//! The host stores an inclusive last ledger. A short-lived entry may be
//! extended without changing its value. This observation is available only
//! to proof clauses, and never becomes an executable import.
use super::*;

fn min(a: &Int, b: &Int) -> Int {
    a.le(b).ite(a, b)
}

impl Execution<'_> {
    // Check every reached request, even if the contract never observes
    // its deadline. A prior host failure cannot be attributed to a later
    // contract error. Pure legacy modifies permissions stay unchanged.
    pub(super) fn validate_renewal(&mut self, slot: &str, op: &str, values: &[Value], live: &Bool) {
        let info = &self.program.defs.storage[slot];
        let (keys, args) = values.split_at(info.keys.len());
        let mut present = self
            .input(&Ty::Bool, function(&format!("has_{slot}"), keys))
            .test();
        for e in &self.effects {
            if let Op::Storage(k, change) = &e.op {
                if k == slot && matches!(change.as_str(), "set" | "remove") {
                    let hit = all(&[e.active.clone(), execute::same_key(keys, &e.args)]);
                    present = hit.ite(&boolean(change == "set"), &present);
                }
            }
        }
        let (ordered, target) = if op == "extend_ttl" {
            (args[0].raw.le(&args[1].raw), &args[1].raw)
        } else {
            (args[1].raw.le(&args[2].raw), &args[0].raw)
        };
        let mut valid = vec![present, ordered];
        if info.domain == 0 {
            self.environment.extend([
                "get_ledger_sequence".into(),
                "get_max_live_until_ledger".into(),
            ]);
            let now = self
                .input(&Ty::U32, Int::new_const("get_ledger_sequence"))
                .raw;
            let cap = self
                .input(&Ty::U32, Int::new_const("get_max_live_until_ledger"))
                .raw;
            self.domain.push(cap.ge(&now));
            valid.push((now + target).le(cap));
        }
        let valid = all(&valid);
        if self.method.rules.iter().any(|r| r.kind == "renews") {
            self.obligations.push(Obligation {
                origin:Origin::Group("renews"),
                label:format!("undefined specification expression in renews: {slot} must exist and accept these bounds"),
                holds:all(&[all(&self.guards),live.clone()]).implies(&valid),
            });
        }
        self.guard(live, valid);
    }

    pub(super) fn deadline(&mut self, slot: &str, keys: &[Value], live: &Bool) -> Value {
        self.environment.extend([
            "get_ledger_sequence".into(),
            "get_max_live_until_ledger".into(),
        ]);
        let now = self
            .input(&Ty::U32, Int::new_const("get_ledger_sequence"))
            .raw;
        let limit = self
            .input(&Ty::U32, Int::new_const("get_max_live_until_ledger"))
            .raw;
        let mut present = self
            .input(&Ty::Bool, function(&format!("has_{slot}"), keys))
            .test();
        let mut end = self
            .input(&Ty::U32, function(&format!("live_until_{slot}"), keys))
            .raw;
        // A network may lower its cap. An existing entry is never shortened.
        self.domain.push(limit.ge(&now));
        self.domain.push(present.implies(end.ge(&now)));
        if self.phase == Phase::After {
            let domain = self.program.defs.storage[slot].domain;
            let created = Int::new_const(format!("new_entry_live_until_{domain}"));
            self.domain
                .push(all(&[created.ge(&now), created.le(&limit)]));
            let mut valid = vec![];
            for effect in &self.effects {
                let Op::Storage(name, op) = &effect.op else {
                    continue;
                };
                if name != slot {
                    continue;
                }
                let (key, args) = effect.args.split_at(keys.len());
                let hit = all(&[effect.active.clone(), execute::same_key(key, keys)]);
                match op.as_str() {
                    "set" => {
                        end = all(&[hit.clone(), present.not()]).ite(&created, &end);
                        present = any(&[hit, present]);
                    }
                    "remove" => present = all(&[hit.not(), present]),
                    "extend_ttl" | "extend_ttl_v2" => {
                        // Use mathematical integers for the sum. Clamping to
                        // the network maximum subsumes u32 saturation.
                        let (allowed, extend, target) = if op == "extend_ttl" {
                            let threshold = &args[0].raw;
                            let target = &args[1].raw;
                            let wanted = min(&(&now + target), &limit);
                            let extend = all(&[(&end - &now).le(threshold), wanted.gt(&end)]);
                            (threshold.le(target), extend.ite(&wanted, &end), target)
                        } else {
                            let (target, lo, hi) = (&args[0].raw, &args[1].raw, &args[2].raw);
                            let wanted = min(&min(&(&now + target), &limit), &(&end + hi));
                            (
                                lo.le(hi),
                                (&wanted - &end).ge(lo).ite(&wanted, &end),
                                target,
                            )
                        };
                        let cap = if domain == 0 {
                            (&now + target).le(&limit)
                        } else {
                            boolean(true)
                        };
                        valid.push(hit.implies(all(&[present.clone(), allowed, cap])));
                        end = hit.ite(&extend, &end);
                    }
                    _ => {}
                }
            }
            // Invalid arguments or a missing live key cannot manufacture
            // a lifetime proof by restricting the successful domain.
            self.guard(live, all(&valid));
        }
        self.guard(live, present);
        Value::atom(Ty::U32, end)
    }
}
