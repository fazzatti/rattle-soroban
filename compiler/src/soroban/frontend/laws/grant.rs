//! The record adapter targets the temporary OpenZeppelin Base layout.
//! Split grants (vault and regulated shares) retain two presence bits.
//! Never conflate a missing grant with a present grant whose amount is 0.
use super::*;
use quote::ToTokens;

pub(super) struct Grant {
    amount: E,
    until: E,
    present: E,
    deadline_present: E,
    split: bool,
    fallback_zero: bool,
}

fn indexed(e: &E) -> Res<(&E, &E)> {
    let E::Index(ix) = e else {
        return Err("bind a grant to a table entry".into());
    };
    path(&ix.expr)?;
    Ok((&ix.expr, &ix.index))
}

impl Scope<'_> {
    pub(super) fn grant(&mut self, binding: &E) -> Res<Grant> {
        if let E::Call(c) = binding {
            let adapter = path(&c.func)?;
            let fallback_zero = adapter == "rattle::proof::grant::split_or_zero";
            if (!fallback_zero && adapter != "rattle::proof::grant::split") || c.args.len() != 2 {
                return Err("use grant::split(amount[key], deadline[key])".into());
            }
            let (a, key) = indexed(&c.args[0])?;
            let (d, key2) = indexed(&c.args[1])?;
            let E::Tuple(pair) = key else {
                return Err("grant keys must be (owner, spender)".into());
            };
            if pair.elems.len() != 2
                || key.to_token_stream().to_string() != key2.to_token_stream().to_string()
            {
                return Err("both grant fields must use the same (owner, spender) key".into());
            }
            for principal in &pair.elems {
                self.binding(principal, &Ty::Address)?;
            }
            let keys = [Ty::Tuple(vec![Ty::Address, Ty::Address])];
            self.table(a, &keys, &Ty::I128)?;
            self.table(d, &keys, &Ty::U32)?;
            for t in [a, d] {
                if self.slot_info(&path(t)?).unwrap().1.domain != 1 {
                    return Err("split grants require two persistent tables".into());
                }
            }
            return Ok(Grant {
                amount: c.args[0].clone(),
                until: c.args[1].clone(),
                present: expr!(#a.has(#key)),
                deadline_present: expr!(#d.has(#key)),
                split: true,
                fallback_zero,
            });
        }
        let (a, key) = indexed(binding)?;
        let valid = match key {
            E::Call(c)
                if self.defs.key_constructors.contains(&path(&c.func)?) && c.args.len() == 2 =>
            {
                for principal in &c.args {
                    self.binding(principal, &Ty::Address)?;
                }
                true
            }
            E::Path(_) => self.names.contains_key(&path(key)?),
            _ => false,
        };
        if !valid {
            return Err(
                "a grant key must be an input or a two-address #[view] record constructor".into(),
            );
        }
        let Some((
            _,
            Slot {
                value: Ty::Named(value),
                keys,
                domain,
                ..
            },
        )) = self.slot_info(&path(a)?)
        else {
            return Err("expected a grant record table".into());
        };
        if *domain != 0
            || !matches!(&keys[..], [Ty::Named(pair)]
            if matches!(self.defs.types.get(pair),Some(Data::Struct(fields))
                if fields.len()==2 && fields.contains(&("owner".into(),Ty::Address))
                && fields.contains(&("spender".into(),Ty::Address))))
        {
            return Err(
                "expected a temporary grant record keyed by owner and spender addresses".into(),
            );
        }
        if !matches!(self.defs.types.get(value), Some(Data::Struct(f))
            if f.len() == 2 && f.contains(&("amount".into(), Ty::I128))
            && f.contains(&("live_until_ledger".into(), Ty::U32)))
        {
            return Err("a grant record needs amount: i128 and live_until_ledger: u32".into());
        }
        let present: E = expr!(#a.has(#key));
        Ok(Grant {
            amount: expr!(#binding.amount),
            until: expr!(#binding.live_until_ledger),
            deadline_present: present.clone(),
            present,
            split: false,
            fallback_zero: false,
        })
    }
}

impl Grant {
    // Ordered OpenZeppelin Base spending errors. Bind the error enum
    // explicitly. These checks add no success assumptions or permissions.
    pub(super) fn errors(
        &self,
        env: &E,
        balance: &E,
        from: &E,
        to: Option<&E>,
        n: &E,
        error: &E,
    ) -> Res<Vec<E>> {
        if self.split {
            return Err("Base rejection order requires a record grant".into());
        }
        path(error)?;
        let remaining = self.remaining(env);
        let usable = self.available(n, env);
        let until = &self.until;
        let mut cases = vec![
            expr!((#n < 0, #error::LessThanZero)),
            expr!((#n >= 0 && (#remaining) < #n, #error::InsufficientAllowance)),
            expr!((#n > 0 && (#remaining) >= #n && #until > #env.ledger().max_live_until_ledger(),
                #error::InvalidLiveUntilLedger)),
            expr!(((#usable) && #balance[#from] < #n, #error::InsufficientBalance)),
        ];
        if let Some(to) = to {
            cases.push(expr!(((#usable) && #from != #to && #balance[#from] >= #n
                && #balance[#to] > i128::MAX - #n, #error::MathOverflow)));
        }
        Ok(cases)
    }

    fn live(&self, env: &E) -> E {
        let Self {
            present,
            deadline_present,
            until,
            ..
        } = self;
        if !self.split || self.fallback_zero {
            // A record has one presence bit. For the fallback split layout
            // a numeric entry defaults to zero, including at ledger zero.
            expr!(#present && #until >= #env.ledger().sequence())
        } else {
            expr!(#present && #deadline_present && #until >= #env.ledger().sequence())
        }
    }

    pub(super) fn remaining(&self, env: &E) -> E {
        let live = self.live(env);
        let a = &self.amount;
        expr!(if #live { #a } else { 0 })
    }

    pub(super) fn available(&self, n: &E, env: &E) -> E {
        let live = self.live(env);
        let (a, d) = (&self.amount, &self.until);
        if self.split {
            expr!(#n == 0 || (#n > 0 && #live && #a >= #n))
        } else {
            // Base also checks a live stored amount on a zero spend, and
            // revalidates the deadline when writing a positive remainder.
            expr!((#n == 0 && (!(#live) || #a >= 0)) ||
                (#n > 0 && #live && #a >= #n && #d <= #env.ledger().max_live_until_ledger()))
        }
    }

    pub(super) fn spend(&self, n: &E, env: &E) -> Clauses {
        let Self {
            amount: a,
            until: d,
            present: p,
            deadline_present: h,
            ..
        } = self;
        let live = self.live(env);
        let stored = if !self.split || self.fallback_zero {
            p.clone()
        } else {
            expr!(#p && #h)
        };
        let mut rows = vec![
            (
                "traps_if",
                expr!(#n < 0 || (#n > 0 && (!(#live) || #a < #n))),
            ),
            ("ensures", expr!(#n == 0 || (#stored))),
            ("ensures", expr!(#n != 0 || #p == old(#p))),
            ("ensures", expr!(!#p || #a == old(#a) - #n)),
            ("ensures", expr!(!#h || #d == old(#d))),
        ];
        if self.split {
            rows.push(("ensures", expr!(#h == old(#h))));
        }
        rows
    }

    pub(super) fn approve(&self, n: &E, deadline: &E, env: &E) -> Clauses {
        let Self {
            amount: a,
            until: d,
            present: p,
            deadline_present: h,
            ..
        } = self;
        vec![
            (
                "traps_if",
                expr!(#n < 0 || #deadline > #env.ledger().max_live_until_ledger()),
            ),
            (
                "traps_if",
                expr!(#n > 0 && #deadline < #env.ledger().sequence()),
            ),
            (
                "ensures",
                if self.split {
                    expr!(#p && #h && #a == #n && #d == #deadline)
                } else {
                    expr!(#p && #a == #n && #d == #deadline)
                },
            ),
        ]
    }
}
