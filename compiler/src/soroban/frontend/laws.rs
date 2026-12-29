//! The standard verification library expands to the same typed obligations
//! that authors can write inline. It has no executable imports, no implicit
//! preconditions and no authority to add a storage or host permission.
mod grant;
mod prices;
#[cfg(test)]
#[path = "../../../tests/internal/proof_syntax.rs"]
mod tests;

use super::*;

use syn::{parse_quote as expr, Ident};

type Clauses = Vec<(&'static str, E)>;

// A key view must be a total value constructor. Reading a table to compute
// a key would select a different object on either side of old(...). Check
// the actual syntax before lowering or scalar replacement can erase it.
pub(super) fn constructor(f: &parse::Body) -> Option<String> {
    if !f.view {
        return None;
    }
    let [syn::Stmt::Expr(E::Struct(s), None)] = f.block.stmts.as_slice() else {
        return None;
    };
    key_view(&f.sig, s)
}

fn key_view(sig: &syn::Signature, s: &syn::ExprStruct) -> Option<String> {
    let mut names = Vec::new();
    for arg in &sig.inputs {
        let syn::FnArg::Typed(p) = arg else {
            return None;
        };
        let syn::Pat::Ident(name) = &*p.pat else {
            return None;
        };
        names.push(name.ident.to_string());
    }
    if s.rest.is_some() || names.len() != 2 || s.fields.len() != 2 {
        return None;
    }
    // Field order in a struct literal is immaterial. The first argument
    // must be the owner and the second argument the delegate.
    for (role, arg) in ["owner", "spender"].into_iter().zip(names) {
        let field = s
            .fields
            .iter()
            .find(|field| matches!(&field.member, syn::Member::Named(n) if n == role))?;
        if path(&field.expr).ok()? != arg {
            return None;
        }
    }
    Some(sig.ident.to_string())
}

impl Scope<'_> {
    fn table(&self, table: &E, keys: &[Ty], value: &Ty) -> Res<()> {
        let name = path(table)?;
        if self
            .slot_info(&name)
            .is_some_and(|(_, slot)| slot.keys == keys && &slot.value == value)
        {
            return Ok(());
        }
        Err(format!(
            "{name} must be storage with keys {keys:?} and value {value:?}"
        ))
    }

    // Only expressions with the same value at entry and return may select
    // the participants, even if a local in the executable body is mutated.
    fn binding(&mut self, e: &E, ty: &Ty) -> Res<()> {
        let base = match e {
            E::MethodCall(m) if m.method == "address" && m.args.is_empty() => &*m.receiver,
            _ => e,
        };
        let input = |e: &E| path(e).is_ok_and(|id| self.names.contains_key(&id));
        let element = matches!(base,E::Index(ix) if input(&ix.expr) && input(&ix.index));
        let stable = element
            || matches!(base, E::Lit(_))
            || path(base).is_ok_and(|id| {
                self.names.contains_key(&id)
                    || self.literals.contains_key(&id)
                    || self.defs.constants.contains_key(&id)
            });
        if !stable {
            return Err("bind a parameter, constant, literal or muxed address projection".into());
        }
        self.expr(e, Some(ty))?.expect(ty)?;
        Ok(())
    }

    fn movement(&mut self, args: &[&E]) -> Res<E> {
        count("fungible transfer", args.len(), 4)?;
        let (b, from, to, n) = (args[0], args[1], args[2], args[3]);
        self.table(b, &[Ty::Address], &Ty::I128)?;
        self.binding(from, &Ty::Address)?;
        self.binding(to, &Ty::Address)?;
        self.binding(n, &Ty::I128)?;
        Ok(expr!(#n >= 0 && #n <= #b[#from] &&
            (#from == #to || #n == 0 || #b[#to] <= i128::MAX - #n)))
    }

    pub(super) fn law_predicate(&mut self, name: &str, args: &[&E]) -> Res<E> {
        match (name, args) {
            ("fungible::can_move", _) => self.movement(args),
            ("grant::available", [slot, n]) => {
                self.binding(n, &Ty::I128)?;
                Ok(self.grant(slot)?.available(n, &self.clock()?))
            }
            ("grant::remaining", [slot]) => Ok(self.grant(slot)?.remaining(&self.clock()?)),
            ("policy::eligible", [deadline, permitted]) => {
                let env = self.clock()?;
                self.expr(deadline, Some(&Ty::U64))?.expect(&Ty::U64)?;
                Ok(expr!((#deadline) > #env.ledger().timestamp() && (#permitted)))
            }
            ("policy::unlocked", [b, lock, owner]) => {
                self.table(b, &[Ty::Address], &Ty::I128)?;
                self.table(lock, &[Ty::Address], &Ty::I128)?;
                self.binding(owner, &Ty::Address)?;
                Ok(expr!(#b[#owner] >= #lock[#owner]))
            }
            ("policy::daily_cap", [sent, owner, cap]) => {
                self.table(sent, &[Ty::Tuple(vec![Ty::Address, Ty::U64])], &Ty::I128)?;
                self.binding(cap, &Ty::I128)?;
                let env = self.clock()?;
                Ok(expr!(#sent[(#owner, #env.ledger().timestamp() / 86400)] <= #cap))
            }
            ("vault::scale", [value, offset]) => {
                self.expr(value, Some(&Ty::I128))?.expect(&Ty::I128)?;
                self.binding(offset, &Ty::U32)?;
                // Use an independent finite graph for the 11 supported
                // decimal offsets, without executing the contract's loop.
                let mut exact = expr!(#offset == 0 && #value == 1);
                for i in 1..=10u32 {
                    let scale = 10i128.pow(i);
                    exact = expr!((#exact) || (#offset == #i && #value == #scale));
                }
                Ok(exact)
            }
            (id, _) if id.starts_with("vault::") => self.price(id, args),
            _ => Err(format!(
                "unknown proof predicate or wrong arguments: {name}"
            )),
        }
    }

    fn clock(&self) -> Res<E> {
        let name = self
            .env
            .ok_or("bind an SDK environment to use the ledger clock")?;
        syn::parse_str(name).map_err(parse::syn_diagnostic)
    }

    fn changes(&mut self, name: &str, args: &[&E]) -> Res<Clauses> {
        let mut rows = vec![];
        match (name, args) {
            ("fungible::move_exact", [b, from, to, n]) => {
                let valid = self.movement(args)?;
                rows.extend([
                    ("traps_if", expr!(!(#valid))),
                    (
                        "ensures",
                        expr!(#from == #to || #b[#from] == old(#b[#from]) - #n),
                    ),
                    (
                        "ensures",
                        expr!(#from == #to || #b[#to] == old(#b[#to]) + #n),
                    ),
                    (
                        "ensures",
                        expr!(#from != #to || #b[#from] == old(#b[#from])),
                    ),
                    ("ensures", expr!(#b[#from] >= 0)),
                    (
                        "ensures",
                        expr!(#from == #to || #b[#from] + #b[#to] == old(#b[#from]) + old(#b[#to])),
                    ),
                ]);
            }
            ("fungible::burn" | "fungible::issue", [b, who, n] | [b, who, n, _]) => {
                self.table(b, &[Ty::Address], &Ty::I128)?;
                self.binding(who, &Ty::Address)?;
                self.binding(n, &Ty::I128)?;
                let burn = name == "fungible::burn";
                if burn {
                    rows.push(("traps_if", expr!(#n < 0 || #n > #b[#who])));
                    rows.push(("ensures", expr!(#b[#who] == old(#b[#who]) - #n)));
                    rows.push(("ensures", expr!(#b[#who] >= 0)));
                } else {
                    rows.push(("traps_if", expr!(#n < 0)));
                    rows.push(("ensures", expr!(#b[#who] == old(#b[#who]) + #n)));
                }
                if let Some(s) = args.get(3) {
                    self.table(s, &[], &Ty::I128)?;
                    let change = if burn {
                        expr!(#s == old(#s) - #n && #s >= 0)
                    } else {
                        expr!(#s == old(#s) + #n)
                    };
                    rows.push(("ensures", change));
                }
            }
            ("grant::spend", [slot, n]) => {
                self.binding(n, &Ty::I128)?;
                rows = self.grant(slot)?.spend(n, &self.clock()?);
            }
            ("grant::approve", [slot, n, until]) => {
                self.binding(n, &Ty::I128)?;
                self.binding(until, &Ty::U32)?;
                rows = self.grant(slot)?.approve(n, until, &self.clock()?);
            }
            ("nft::owner", [owner, token, who]) => {
                self.table(owner, &[Ty::U32], &Ty::Address)?;
                self.binding(token, &Ty::U32)?;
                self.binding(who, &Ty::Address)?;
                rows.push((
                    "ensures",
                    expr!(#owner.has(#token) && #owner[#token] == #who),
                ));
            }
            ("nft::clear_approval", [approved, until, token]) => {
                self.table(approved, &[Ty::U32], &Ty::Address)?;
                self.table(until, &[Ty::U32], &Ty::U32)?;
                self.binding(token, &Ty::U32)?;
                rows.push((
                    "ensures",
                    expr!(!#approved.has(#token) && !#until.has(#token)),
                ));
            }
            _ => return Err("unknown proof rule or wrong arguments".into()),
        }
        Ok(rows)
    }

    pub(super) fn library(
        &mut self,
        keyword: &Ident,
        name: &str,
        args: &[&E],
        frames: &mut BTreeSet<String>,
        rules: &mut Vec<Rule>,
    ) -> Res<()> {
        let span = keyword.span();
        let actual = args
            .iter()
            .map(|e| rules::spelling(e))
            .collect::<Vec<_>>()
            .join(", ");
        let site = format!("{name}({actual}) applied on line {}", span.start().line);
        if let ("grant::transfer_errors", [grant, b, from, _, n, error])
        | ("grant::burn_errors", [grant, b, from, n, error]) = (name, args)
        {
            self.table(b, &[Ty::Address], &Ty::I128)?;
            self.binding(from, &Ty::Address)?;
            self.binding(n, &Ty::I128)?;
            let to = if args.len() == 6 {
                self.binding(args[3], &Ty::Address)?;
                Some(args[3])
            } else {
                None
            };
            let cases = self
                .grant(grant)?
                .errors(&self.clock()?, b, from, to, n, error)?;
            let mut rule = self.rule(&(Ident::new("rejects", span), cases), frames, Some(site))?;
            rule.text = rule.expansions.join(", ");
            rules.push(rule);
            return Ok(());
        }
        // Generate before type checking so the same checker prints and
        // validates the value promises and their independent write frame.
        let mut clauses = self
            .changes(name, args)?
            .into_iter()
            .map(|(kind, term)| (kind, vec![term]))
            .collect::<Vec<_>>();
        // An explicit, wider modifies clause cannot weaken the library's
        // promise about unrelated accounts. A restriction grants no access.
        let mut entries: Vec<E> = vec![];
        match (name, args) {
            ("fungible::move_exact", [table, from, to, _]) => {
                entries.extend([expr!(#table[#from]), expr!(#table[#to])]);
            }
            ("fungible::issue" | "fungible::burn", [table, who, ..]) => {
                entries.push(expr!(#table[#who]))
            }
            ("grant::spend" | "grant::approve", [binding, amount, ..]) => {
                let fields = match binding {
                    E::Call(call) => call.args.iter().collect::<Vec<_>>(),
                    _ => vec![*binding],
                };
                for field in fields {
                    entries.push(if name == "grant::spend" {
                        expr!(if #amount > 0 { #field })
                    } else {
                        field.clone()
                    });
                }
            }
            _ => {}
        }
        if !entries.is_empty() {
            clauses.push(("modifies", entries));
        }
        for (kind, terms) in clauses {
            // A generated frame constrains this law independently of
            // the caller's frame. It never substitutes for a permission.
            let mut local = BTreeSet::new();
            let target = if kind == "modifies" {
                &mut local
            } else {
                &mut *frames
            };
            let text = rules::generated(quote::quote!(#(#terms),*));
            let clause = (Ident::new(kind, span), terms);
            let mut rule = self.rule(&clause, target, Some(site.clone()))?;
            if kind == "modifies" {
                rule.kind = "confines".into();
                if name == "fungible::move_exact" {
                    rule.lemmas.insert(Lemma::Transfer);
                }
            }
            rule.text = text;
            rules.push(rule);
        }
        Ok(())
    }
}
