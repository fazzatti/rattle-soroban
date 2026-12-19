//! Translate the declarative contract into obligations over Wasm outcomes.
use super::{
    canonical, counterexample, digest, require, satisfiable, smt_query, solver_for, Contract,
    Module, Outcome, Result, Slot, Storage,
};
use crate::spec::{Clause, Kind, Term};
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path};
use z3::{
    ast::{Ast, Bool, BV},
    Model, Params, SatResult, Solver,
};

/// Decode a validated key name independently of the code generator.
fn symbol(name: &str) -> u64 {
    let alphabet = b"_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let bits = name.bytes().fold(0u64, |value, byte| {
        let digit = alphabet
            .iter()
            .position(|b| *b == byte)
            .expect("validated small symbol");
        value * 64 + digit as u64 + 1
    });
    bits * 256 + 14
}

fn unsigned(word: &BV) -> BV {
    word.extract(63, 32).zero_ext(32)
}

fn prior(slot: &Slot) -> BV {
    slot.present.ite(&unsigned(&slot.raw), &BV::from_u64(0, 64))
}

fn render(clause: &Clause) -> String {
    fn sum(terms: &[Term]) -> String {
        terms
            .iter()
            .map(|t| match t {
                Term::Literal(n) => n.to_string(),
                Term::Name(name) => name.clone(),
                Term::Old(name) => format!("old({name})"),
            })
            .collect::<Vec<_>>()
            .join(" + ")
    }
    let kind = match clause.kind {
        Kind::Requires => "requires",
        Kind::Ensures => "ensures",
        Kind::TrapsIf => "traps_if",
    };
    format!(
        "line {}: {kind} {{ {} {} {} }}",
        clause.line,
        sum(&clause.left),
        clause.op,
        sum(&clause.right)
    )
}

struct Inputs<'a> {
    contract: &'a Contract,
    args: Vec<BV>,
    keys: BTreeMap<&'a str, u64>,
    before: Storage,
    writable: BTreeSet<u64>,
    valid_args: Bool,
    valid_slots: Bool,
}

impl<'a> Inputs<'a> {
    fn new(contract: &'a Contract) -> Self {
        let args: Vec<_> = contract
            .args
            .iter()
            .map(|arg| BV::new_const(format!("arg_{arg}"), 64))
            .collect();
        let keys: BTreeMap<_, _> = contract
            .keys
            .iter()
            .map(|k| (k.as_str(), symbol(k)))
            .collect();
        let before: Storage = keys
            .iter()
            .map(|(name, &key)| {
                (
                    key,
                    Slot {
                        present: Bool::new_const(format!("present_{name}")),
                        raw: BV::new_const(format!("raw_{name}"), 64),
                    },
                )
            })
            .collect();
        let valid_args = Bool::and(&args.iter().map(canonical).collect::<Vec<_>>());
        let valid_slots = Bool::and(
            &before
                .values()
                .map(|slot| slot.present.implies(canonical(&slot.raw)))
                .collect::<Vec<_>>(),
        );
        let mut writable = BTreeSet::new();
        for clause in contract.clauses.iter().filter(|c| c.kind == Kind::Ensures) {
            for term in clause.left.iter().chain(&clause.right) {
                if let Term::Name(name) = term {
                    if let Some(&key) = keys.get(name.as_str()) {
                        writable.insert(key);
                    }
                }
            }
        }
        Self {
            contract,
            args,
            keys,
            before,
            writable,
            valid_args,
            valid_slots,
        }
    }

    fn clauses(&self, kind: Kind) -> impl Iterator<Item = &Clause> {
        self.contract.clauses.iter().filter(move |c| c.kind == kind)
    }

    fn value(&self, term: &Term, after: Option<&Outcome>) -> BV {
        match term {
            Term::Literal(n) => BV::from_u64((*n).into(), 64),
            Term::Old(key) => prior(&self.before[&self.keys[key.as_str()]]),
            Term::Name(name) if name == "result" => unsigned(
                after
                    .and_then(|s| s.result.as_ref())
                    .expect("postcondition on a return"),
            ),
            Term::Name(name) => {
                if let Some(i) = self.contract.args.iter().position(|arg| arg == name) {
                    return unsigned(&self.args[i]);
                }
                let code = self.keys[name.as_str()];
                match after {
                    None => prior(&self.before[&code]),
                    Some(s) => unsigned(&s.slots[&code].raw),
                }
            }
        }
    }

    fn evaluate(&self, clause: &Clause, after: Option<&Outcome>) -> Bool {
        // The validated sum length makes these widened mathematical sums
        // exact. The executable Wasm is independently checked for overflow.
        let sum = |terms: &[Term]| {
            terms.iter().fold(BV::from_u64(0, 64), |total, term| {
                total.bvadd(self.value(term, after))
            })
        };
        let left = sum(&clause.left);
        let right = sum(&clause.right);
        match clause.op.as_str() {
            "==" => left.eq(&right),
            "!=" => left.eq(&right).not(),
            "<" => left.bvult(&right),
            "<=" => left.bvule(&right),
            ">" => left.bvugt(&right),
            ">=" => left.bvuge(&right),
            _ => unreachable!("validated comparison"),
        }
    }

    fn domain(&self) -> Result<Domain> {
        let valid = Bool::and(&[&self.valid_args, &self.valid_slots]);
        let requires = self
            .clauses(Kind::Requires)
            .map(|c| self.evaluate(c, None))
            .collect::<Vec<_>>();
        let pre = Bool::and(&requires);
        let traps = self
            .clauses(Kind::TrapsIf)
            .map(|c| self.evaluate(c, None))
            .collect::<Vec<_>>();
        let possible = |label: &str, condition: &Bool| -> Result<()> {
            let solver = solver_for(&Bool::and(&[&valid, condition]))?;
            require(
                satisfiable(&solver, label)?,
                format!("{}: unsatisfiable {label}", self.contract.name),
            )
        };
        possible("requires", &pre)?;
        for trap in &traps {
            possible("traps_if", trap)?;
        }
        let partition = (!traps.is_empty()).then(|| valid.implies(pre.xor(Bool::or(&traps))));
        let succeeds = Bool::and(&[&valid, &pre]);
        Ok(Domain {
            valid,
            succeeds,
            partition,
            traps,
            partial: !requires.is_empty() && pre.simplify().as_bool() != Some(true),
        })
    }

    fn obligations(&self, domain: &Domain, s: &Outcome) -> Vec<(String, Bool)> {
        let mut checks = vec![
            (
                "invalid ledger access or value".into(),
                s.accesses_ok.clone(),
            ),
            (
                "write outside the specified storage keys".into(),
                Bool::from_bool(s.writes.iter().all(|k| self.writable.contains(k))),
            ),
        ];
        if let Some(partition) = &domain.partition {
            checks.push((
                "requires and traps_if overlap or leave a gap".into(),
                partition.clone(),
            ));
        }
        match &s.result {
            None => {
                checks.push((
                    "write before trap".into(),
                    Bool::from_bool(s.writes.is_empty()),
                ));
                checks.push((
                    "unexpected trap under requires".into(),
                    domain.succeeds.not(),
                ));
            }
            Some(result) => {
                // These safety checks also apply outside the success domain.
                checks.push((
                    "accepted malformed argument".into(),
                    self.valid_args.clone(),
                ));
                checks.push((
                    "accepted malformed storage read".into(),
                    s.invalid_read.not(),
                ));
                checks.push(("malformed returned u32".into(), canonical(result)));
                for (clause, trap) in self.clauses(Kind::TrapsIf).zip(&domain.traps) {
                    checks.push((
                        format!("expected a trap under {}", render(clause)),
                        Bool::and(&[&domain.valid, trap]).not(),
                    ));
                }
                for (key, code) in &self.keys {
                    if self.writable.contains(code) {
                        let slot = &s.slots[code];
                        checks.push((
                            format!("missing or invalid final '{key}'"),
                            domain
                                .succeeds
                                .implies(Bool::and(&[&slot.present, &canonical(&slot.raw)])),
                        ));
                    }
                }
                for clause in self.clauses(Kind::Ensures) {
                    checks.push((
                        render(clause),
                        domain.succeeds.implies(self.evaluate(clause, Some(s))),
                    ));
                }
            }
        }
        checks
    }

    /// Only after a violation has been proved possible, try to find a
    /// smaller witness. Timeout here retains the original counterexample.
    fn simple_model(&self, solver: &Solver) -> Result<Model> {
        let initial = solver.get_model().ok_or("missing counterexample model")?;
        let mut params = Params::new();
        params.set_u32("timeout", 300);
        solver.set_params(&params)?;
        let empty = Bool::and(
            &self
                .before
                .values()
                .map(|s| s.present.not())
                .collect::<Vec<_>>(),
        );
        for bound in [0, 1, 4] {
            let limit = BV::from_u64(bound, 64);
            let small = self
                .args
                .iter()
                .map(unsigned)
                .chain(self.before.values().map(prior))
                .map(|v| v.bvule(&limit))
                .collect::<Vec<_>>();
            for storage in [&empty, &self.valid_slots] {
                let mut assumptions = vec![self.valid_args.clone(), storage.clone()];
                assumptions.extend_from_slice(&small);
                if solver.check_assumptions(&assumptions) == SatResult::Sat {
                    return solver
                        .get_model()
                        .ok_or_else(|| "missing counterexample model".into());
                }
            }
        }
        Ok(initial)
    }

    fn witness(&self, model: &Model, paths: &[Outcome], domain: &Domain) -> String {
        let yes = |expr: &Bool| model.eval(expr, true).and_then(|b| b.as_bool()) == Some(true);
        let show = |word: &BV| match model.eval(word, true).and_then(|v| v.as_u64()) {
            Some(n) if n as u32 == 4 => (n >> 32).to_string(),
            Some(n) => format!("raw=0x{n:016x}"),
            None => "?".to_string(),
        };
        let storage = |slots: &Storage| {
            let entries = self
                .keys
                .iter()
                .map(|(name, id)| {
                    let slot = &slots[id];
                    let value = if yes(&slot.present) {
                        show(&slot.raw)
                    } else {
                        "absent".to_owned()
                    };
                    format!("{name}={value}")
                })
                .collect::<Vec<_>>();
            format!("{{{}}}", entries.join(", "))
        };
        let args = self
            .contract
            .args
            .iter()
            .zip(&self.args)
            .map(|(name, value)| format!("{name}={}", show(value)))
            .collect::<Vec<_>>()
            .join(", ");
        let detail = format!(
            "{}: counterexample ({args}), before {}",
            self.contract.name,
            storage(&self.before)
        );
        for state in paths.iter().filter(|s| yes(&s.path)) {
            let failed = self
                .obligations(domain, state)
                .into_iter()
                .filter_map(|(reason, condition)| (!yes(&condition)).then_some(reason))
                .collect::<Vec<_>>();
            if !failed.is_empty() {
                let outcome = state
                    .result
                    .as_ref()
                    .map(|word| format!("result={}", show(word)))
                    .unwrap_or_else(|| "trap".into());
                return format!(
                    "{detail}, {outcome}, after {}, writes={}\n  {}",
                    storage(&state.slots),
                    state.writes.len(),
                    failed.join("\n  ")
                );
            }
        }
        format!("{detail}: uncovered execution")
    }

    fn prove(&self, module: &Module<'_>, hash: &str) -> Result<String> {
        let name = &self.contract.name;
        let domain = self.domain()?;
        let paths = module.paths(name, &self.args, &self.before)?;
        let violation = counterexample(&paths, |state| {
            let checks = self.obligations(&domain, state);
            Bool::and(&checks.iter().map(|(_, expr)| expr).collect::<Vec<_>>())
        });
        let solver = solver_for(&violation)?;
        let query = smt_query(&solver, name, hash);
        if satisfiable(&solver, name)? {
            return Err(self
                .witness(&self.simple_model(&solver)?, &paths, &domain)
                .into());
        }
        let scope = if domain.partition.is_none() && domain.partial {
            "success required only under requires"
        } else {
            "all typed inputs"
        };
        println!(
            "{name}: UNSAT, {} paths, {} ensures, {scope}",
            paths.len(),
            self.clauses(Kind::Ensures).count()
        );
        Ok(query)
    }
}

struct Domain {
    valid: Bool,
    succeeds: Bool,
    partition: Option<Bool>,
    traps: Vec<Bool>,
    partial: bool,
}

/// Prove all exports before making any result available for replay.
pub fn verify(wasm: &[u8], contracts: &[Contract], output: Option<&Path>) -> Result<()> {
    for c in contracts {
        c.validate()?;
    }
    let signatures = contracts
        .iter()
        .map(|c| (c.name.as_str(), c.args.as_slice()))
        .collect::<Vec<_>>();
    let module = super::decode(wasm, &signatures)?;
    let hash = digest(wasm);
    println!(
        "SHA-256 {hash} ({} bytes), Z3 {}",
        wasm.len(),
        z3::full_version()
    );
    let mut queries = Vec::new();
    for contract in contracts {
        let query = Inputs::new(contract).prove(&module, &hash)?;
        queries.push((&contract.name, query));
    }
    if let Some(dir) = output {
        fs::create_dir_all(dir)?;
        for (name, query) in queries {
            fs::write(dir.join(format!("{name}.smt2")), query)?;
        }
        let mut manifest = serde_json::to_string_pretty(contracts)?;
        manifest.push('\n');
        fs::write(dir.join("spec.json"), manifest)?;
    }
    println!("PASS: all exported functions verified");
    Ok(())
}
