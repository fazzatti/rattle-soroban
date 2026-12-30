//! Finite instantiation of the *entry* hypothesis and universal symbolic
//! observers at return. A missed hypothesis can cost completeness, never
//! allow an invalid post-state. Positions include their presence bits.
use super::*;

type Tables = [String; 8];

fn word(value: &Int) -> Value {
    Value::atom(Ty::U32, value.clone())
}

fn in_range(value: &Int) -> Bool {
    all(&[value.ge(0), value.le(u32::MAX)])
}

impl State<'_> {
    fn at(&mut self, name: &str, index: &Value, post: bool) -> Cell {
        self.cell(name, std::slice::from_ref(index), post)
    }

    // The two projections are the same left inverses used when the guest
    // constructs a tuple. They imply injectivity, including the swapped
    // tail case. Use separate symbols for address and index.
    fn position(&mut self, owner: &Value, i: &Value) -> Value {
        let ty = Ty::Tuple(vec![Ty::Address, Ty::U32]);
        let raw = function(&format!("new_{ty:?}_"), &[owner.clone(), i.clone()]);
        let pair = Value::atom(ty, raw);
        self.before.push(execute::field(&pair, "0").eq(&owner.raw));
        self.before.push(execute::field(&pair, "1").eq(&i.raw));
        pair
    }

    // Each live ID points to two occupied positions. A removed ID must
    // leave neither inverse, even if it had index zero.
    fn forward(&mut self, t: &Tables, id: &Value, post: bool) -> Bool {
        let owner = self.at(&t[0], id, post);
        let local = self.at(&t[2], id, post);
        let global = self.at(&t[4], id, post);
        let addr = Value::atom(Ty::Address, owner.raw);
        let index = self.position(&addr, &word(&local.raw));
        let local_id = self.at(&t[3], &index, post);
        let global_id = self.at(&t[5], &word(&global.raw), post);
        let count = self.at(&t[1], &addr, post).number();
        let supply = self.cell(&t[6], &[], post).number();
        let next = self.cell(&t[7], &[], post).number();
        all(&[
            owner.has.eq(&local.has),
            owner.has.eq(&global.has),
            owner.has.implies(all(&[
                id.raw.lt(next),
                local.raw.lt(count),
                global.raw.lt(supply),
                local_id.has,
                local_id.raw.eq(&id.raw),
                global_id.has,
                global_id.raw.eq(&id.raw),
            ])),
        ])
    }

    // Every position strictly below the bound is occupied and points
    // back. No live tail is allowed above it. Both directions matter.
    fn inverse(&mut self, t: &Tables, owner: Option<&Value>, i: &Value, post: bool) -> Bool {
        let (token, limit, index) = if let Some(addr) = owner {
            let pair = self.position(addr, i);
            (
                self.at(&t[3], &pair, post),
                self.at(&t[1], addr, post).number(),
                &t[2],
            )
        } else {
            (
                self.at(&t[5], i, post),
                self.cell(&t[6], &[], post).number(),
                &t[4],
            )
        };
        let id = word(&token.raw);
        let held = self.at(&t[0], &id, post);
        let inverse = self.at(index, &id, post);
        let mut checks = vec![held.has, inverse.has, inverse.raw.eq(&i.raw)];
        if let Some(addr) = owner {
            checks.push(held.raw.eq(&addr.raw));
        }
        all(&[
            token.has.eq(i.raw.lt(&limit)),
            token.has.implies(all(&checks)),
        ])
    }

    pub(super) fn enumeration(&mut self, t: &Tables) {
        if !self.base
            && !t
                .iter()
                .any(|name| changes(self.effects, name).next().is_some())
        {
            return;
        }
        let id = word(&Int::new_const("enum_token"));
        let owner = Value::atom(Ty::Address, Int::new_const("enum_owner"));
        let pos = word(&Int::new_const("enum_position"));
        self.before.extend([in_range(&id.raw), in_range(&pos.raw)]);
        if !self.base {
            for effect in self.effects {
                let Op::Storage(key, _) = &effect.op else {
                    continue;
                };
                // Instantiate only at well-typed keys. Inactive unrolled
                // iterations can contain out-of-range symbolic operands.
                let hypothesis = if key == &t[0] || key == &t[2] || key == &t[4] {
                    let at = &effect.args[0];
                    in_range(&at.raw).implies(self.forward(t, at, false))
                } else if key == &t[3] {
                    let addr = Value::atom(Ty::Address, execute::field(&effect.args[0], "0"));
                    let i = word(&execute::field(&effect.args[0], "1"));
                    in_range(&i.raw).implies(self.inverse(t, Some(&addr), &i, false))
                } else if key == &t[5] {
                    let i = &effect.args[0];
                    in_range(&i.raw).implies(self.inverse(t, None, i, false))
                } else {
                    continue;
                };
                self.before.push(hypothesis);
            }
        }
        for post in [false, true] {
            let checks = [
                self.forward(t, &id, post),
                self.inverse(t, Some(&owner), &pos, post),
                self.inverse(t, None, &pos, post),
                self.cell(&t[6], &[], post).has,
                self.cell(&t[7], &[], post).has,
            ];
            if post {
                self.after.extend(checks);
            } else if !self.base {
                self.before.extend(checks);
            }
        }
        let fresh = self.delta(&t[7], &[]).ge(0);
        let count = self.sum_delta(&t[1]).eq(self.delta(&t[6], &[]));
        self.after.extend([fresh, count]);
        // A new owner record for a retired id below Next would preserve
        // enumeration but violate monotone allocation.
        let before = self.at(&t[0], &id, false);
        let after = self.at(&t[0], &id, true);
        let start = self.cell(&t[7], &[], false).number();
        self.after
            .push(all(&[before.has.not(), after.has]).implies(id.raw.ge(start)));
    }
}
