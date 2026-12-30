//! SEP-41 local profile. Read the published event schema and the actual
//! values from the lifted trace. Declarations alone cannot discharge it.
//! This is a conservative SDK subset (u64 muxed IDs). Extensions may
//! append topics after the required prefix.
use super::*;
#[cfg(test)]
#[path = "../../../tests/internal/token_profile.rs"]
mod tests;
use stellar_xdr::ScSpecEventDataFormat::{Map, SingleValue, Vec as Sequence};

struct Required {
    topic: &'static str,
    principals: Vec<Value>,
    amount: Value,
    expiry: Option<Value>,
    muxed: Option<Value>,
}

fn equal(a: &Value, b: &Value) -> Bool {
    all(&[boolean(a.ty == b.ty), a.eq(b)])
}

impl Required {
    fn matches(&self, schema: &Event, values: &[Value]) -> Bool {
        if schema.prefixes != [self.topic] || schema.topics.len() < self.principals.len() {
            return boolean(false);
        }
        let mut checks = self
            .principals
            .iter()
            .zip(&schema.topics)
            .map(|(address, i)| equal(address, &values[*i]))
            .collect::<Vec<_>>();
        let data: Vec<_> = schema
            .fields
            .iter()
            .zip(values)
            .enumerate()
            .filter(|(i, _)| !schema.topics.contains(i))
            .map(|(_, ((field, _), value))| (field.as_str(), value))
            .collect();
        // Map field order is immaterial. A vector is positional.
        let field = |name| data.iter().find_map(|(id, v)| (*id == name).then_some(*v));
        let amount = match schema.format {
            Map => field("amount"),
            SingleValue if data.len() == 1 => Some(data[0].1),
            Sequence if self.expiry.is_some() && data.len() == 2 => Some(data[0].1),
            _ => None,
        };
        let Some(amount) = amount else {
            return boolean(false);
        };
        checks.push(equal(amount, &self.amount));
        if let Some(expiry) = &self.expiry {
            let deadline = if schema.format == Sequence {
                Some(data[1].1)
            } else {
                field("live_until_ledger")
            };
            let Some(deadline) = deadline.filter(|_| data.len() == 2) else {
                return boolean(false);
            };
            checks.push(equal(deadline, expiry));
        } else if let Some(id) = &self.muxed {
            if let Some(observed) = field("to_muxed_id").filter(|_| data.len() == 2) {
                checks.push(equal(observed, id));
            } else {
                checks.extend([boolean(data.len() == 1), id.present().not()]);
            }
        } else {
            checks.push(boolean(data.len() == 1));
        }
        all(&checks)
    }
}

impl Execution<'_> {
    pub(super) fn token_profile(&mut self) {
        self.token = true;
        let id = self.method.name.as_str();
        // Argument types and arities were checked by review::profile.
        let offset = usize::from(matches!(id, "transfer_from" | "burn_from"));
        let (topic, count) = match id {
            "transfer" | "transfer_from" => ("transfer", 2),
            "approve" => ("approve", 2),
            "burn" | "burn_from" => ("burn", 1),
            _ => return,
        };
        let mut required = Required {
            topic,
            principals: self.args[offset..offset + count].to_vec(),
            amount: self.args[offset + count].clone(),
            expiry: (id == "approve").then(|| self.args[3].clone()),
            muxed: None,
        };
        let success = all(&self.guards);
        let admitted = all(&[
            success.clone(),
            all(&self.premises),
            required.amount.raw.gt(0),
        ]);
        if id == "transfer" {
            let destination = [self.args[1].clone()];
            required.principals[1] = self.collection(
                "get_address_from_muxed_address",
                &destination,
                &Ty::Address,
                &boolean(true),
            );
            let muxed = self.collection(
                "get_id_from_muxed_address",
                &destination,
                &Ty::Option(Box::new(Ty::U64)),
                &boolean(true),
            );
            let zero_id = function("unbox_U64", std::slice::from_ref(&muxed)).eq(0);
            self.witnesses.extend([
                (
                    "SEP-41 positive plain transfer".into(),
                    all(&[admitted.clone(), muxed.present().not()]),
                ),
                (
                    "SEP-41 positive transfer with ID zero".into(),
                    all(&[admitted, muxed.present(), zero_id]),
                ),
            ]);
            required.muxed = Some(muxed);
        } else {
            self.witnesses
                .push((format!("SEP-41 positive {id}"), admitted));
        }
        let mut count = Int::from(0);
        let mut precise = vec![required.amount.raw.ge(0)];
        for e in &self.effects {
            if let Op::Event(name) = &e.op {
                let schema = &self.program.defs.events[name];
                if schema.prefixes.first().is_some_and(|s| s == topic) {
                    precise.push(e.active.implies(required.matches(schema, &e.args)));
                    count += e.active.ite(&Int::from(1), &Int::from(0));
                }
            }
        }
        precise.push(count.eq(1));
        self.obligations.push(Obligation {
            origin: Origin::Group("emits"),
            label: format!(
                "SEP-41 {topic} event needs the required topics, amount and data exactly once"
            ),
            holds: success.implies(all(&precise)),
        });
    }
}
