//! Translate the declarative contract into obligations over Wasm outcomes.
use super::{
    canonical, counterexample, digest, satisfiable, smt_query, solver_for, Contract, Module,
    Outcome, Result, Slot, Storage,
};
use crate::report::{Counterexample, Report};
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

fn symbol_name(code: u64) -> String {
    let mut bits = code >> 8;
    let mut chars = Vec::new();
    while bits != 0 {
        let index = (bits & 63) as usize;
        if index == 0 {
            return format!("0x{code:x}");
        }
        chars.push(
            b"_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"[index - 1] as char,
        );
        bits >>= 6;
    }
    chars.into_iter().rev().collect()
}

fn unsigned(word: &BV) -> BV {
    word.extract(63, 32).zero_ext(32)
}

fn prior(slot: &Slot) -> BV {
    slot.present.ite(&unsigned(&slot.raw), &BV::from_u64(0, 64))
}

fn render(clause: &Clause) -> String {
    format!("Line {}   {}", clause.line, expression(clause))
}

fn expression(clause: &Clause) -> String {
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
        "{kind} {{ {} {} {} }}",
        sum(&clause.left),
        clause.op,
        sum(&clause.right)
    )
}

/// Frames and ordered effects each have one declaration in the numeric
/// dialect. Clauses can repeat on the same line, so retain their identity.
enum Check<'a> {
    Rule(String),
    Effect(&'static str, String),
    Clause(&'a Clause),
}

fn conditions(contract: &Contract, failures: &[Check<'_>]) -> Vec<(usize, String, bool)> {
    let mut lines = contract
        .clauses
        .iter()
        .map(|clause| {
            let failed = failures
                .iter()
                .any(|f| matches!(f, Check::Clause(c) if std::ptr::eq(*c, clause)));
            (clause.line, expression(clause), failed)
        })
        .collect::<Vec<_>>();
    let effects = &contract.effects;
    let mut effect = |kind, line, value: String| {
        let failed = failures
            .iter()
            .any(|f| matches!(f, Check::Effect(k,_) if *k == kind));
        let text = if value.is_empty() {
            format!("{kind} {{}}")
        } else {
            format!("{kind} {{ {value} }}")
        };
        lines.push((line, text, failed));
    };
    for (name, frame) in [("reads", &effects.reads), ("modifies", &effects.modifies)] {
        if let Some(keys) = frame {
            effect(name, keys.line, keys.value.join(", "));
        }
    }
    if let Some(auth) = &effects.requires_auth {
        effect("requires_auth", auth.line, auth.value.clone());
    }
    if let Some(event) = &effects.emits {
        let args = if event.value.result { "(result)" } else { "" };
        effect("emits", event.line, format!("{}{args}", event.value.topic));
    }
    lines.sort_by_key(|(line, _, _)| *line);
    lines
}

struct Inputs<'a> {
    contract: &'a Contract,
    args: Vec<BV>,
    keys: BTreeMap<&'a str, u64>,
    before: Storage,
    final_keys: BTreeSet<u64>,
    owner: Option<u64>,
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
        let mut before: Storage = keys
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
        // An authorized method starts from a successful constructor. The
        // address handle is opaque and may differ between invocations.
        let owner = contract
            .effects
            .requires_auth
            .as_ref()
            .map(|auth| symbol(&auth.value));
        if let Some(key) = owner {
            before.insert(
                key,
                Slot {
                    present: Bool::from_bool(true),
                    raw: BV::new_const("owner_handle", 32).concat(BV::from_u64(77, 32)),
                },
            );
        }
        let mut final_keys = BTreeSet::new();
        for clause in contract.clauses.iter().filter(|c| c.kind == Kind::Ensures) {
            for term in clause.left.iter().chain(&clause.right) {
                if let Term::Name(name) = term {
                    if let Some(&key) = keys.get(name.as_str()) {
                        final_keys.insert(key);
                    }
                }
            }
        }
        Self {
            contract,
            args,
            keys,
            before,
            final_keys,
            owner,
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

    // Validated sum lengths make these widened mathematical sums exact.
    // Executable Wasm is independently checked for overflow.
    fn sum(&self, terms: &[Term], after: Option<&Outcome>) -> BV {
        terms.iter().fold(BV::from_u64(0, 64), |total, term| {
            total.bvadd(self.value(term, after))
        })
    }

    fn evaluate(&self, clause: &Clause, after: Option<&Outcome>) -> Bool {
        let left = self.sum(&clause.left, after);
        let right = self.sum(&clause.right, after);
        use crate::spec::Comparison;
        match clause.op {
            Comparison::Eq => left.eq(&right),
            Comparison::Ne => left.eq(&right).not(),
            Comparison::Lt => left.bvult(&right),
            Comparison::Le => left.bvule(&right),
            Comparison::Gt => left.bvugt(&right),
            Comparison::Ge => left.bvuge(&right),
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
        let possible = |kind: Kind, label: &str, condition: &Bool| -> Result<()> {
            let solver = solver_for(&Bool::and(&[&valid, condition]))?;
            if !satisfiable(&solver, &self.contract.name)? {
                let clauses = self
                    .clauses(kind)
                    .map(render)
                    .collect::<Vec<_>>()
                    .join("\n    ");
                return Err(format!("  ✗ {:<20}  Invalid specification\n\n    {clauses}\n    No valid input satisfies the {label} condition.",self.contract.name).into());
            }
            Ok(())
        };
        possible(Kind::Requires, "requires", &pre)?;
        for trap in &traps {
            possible(Kind::TrapsIf, "traps_if", trap)?;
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

    fn check_effects(&self, state: &Outcome, checks: &mut Vec<(Check<'_>, Bool)>) {
        let effects = &self.contract.effects;
        let mut check = |kind, reason: String, condition: Bool| {
            checks.push((Check::Effect(kind, reason), condition))
        };
        // Reads are unrestricted within the modeled keys unless listed.
        // A postcondition never grants permission to write.
        if let Some(reads) = &effects.reads {
            for &code in &state.reads {
                if !reads.value.iter().any(|key| symbol(key) == code) {
                    check(
                        "reads",
                        format!(
                            "Line {}   reads {{ {} }}\n    Unexpected read of '{}'.",
                            reads.line,
                            reads.value.join(", "),
                            symbol_name(code)
                        ),
                        Bool::from_bool(false),
                    );
                }
            }
        }
        for &code in &state.writes {
            let key = symbol_name(code);
            let reason = match &effects.modifies {
                Some(clause) if clause.value.iter().any(|k| symbol(k) == code) => continue,
                Some(clause) => format!("Line {}   modifies {{ {} }}\n    Unexpected write to '{key}'.", clause.line, clause.value.join(", ")),
                None => format!("Unexpected write to '{key}'. No storage writes were declared.\n    If intended, declare modifies {{ {key} }}."),
            };
            check("modifies", reason, Bool::from_bool(false));
        }

        if let Some(auth) = &effects.requires_auth {
            let owner = &self.before[&symbol(&auth.value)].raw;
            let authorized = match state.authorizations.as_slice() {
                [address] if !state.late_auth => address.eq(owner),
                [] if state.result.is_none() => Bool::from_bool(true),
                _ => Bool::from_bool(false),
            };
            let advice = match state.authorizations.as_slice() {
                [] => format!(
                    "Call auth::require(\"{}\") before any write or event.",
                    auth.value
                ),
                [_] if state.late_auth => {
                    "Move the authorization check before any write or event.".into()
                }
                [_] => format!(
                    "Request authorization from the address stored in '{}'.",
                    auth.value
                ),
                _ => "Request authorization exactly once.".into(),
            };
            check(
                "requires_auth",
                format!(
                    "Line {}   requires_auth {{ {} }}\n    {advice}",
                    auth.line, auth.value
                ),
                authorized,
            );
        } else {
            check(
                "requires_auth",
                "unexpected authorization request".into(),
                Bool::from_bool(state.authorizations.is_empty()),
            );
        }

        match (&effects.emits, &state.result) {
            (Some(event), Some(result)) => {
                let declared = &event.value;
                let (matches, advice) = match state.events.as_slice() {
                    [(topic, data)] if *topic == symbol(&declared.topic) => {
                        if declared.result {
                            (data.eq(result), "The event must carry the returned value.")
                        } else {
                            (canonical(data), "The event must carry a valid u32.")
                        }
                    }
                    [_] => (
                        Bool::from_bool(false),
                        "The event topic must match the declaration.",
                    ),
                    _ => (
                        Bool::from_bool(false),
                        "Emit the declared event exactly once.",
                    ),
                };
                let payload = if declared.result { "(result)" } else { "" };
                check(
                    "emits",
                    format!(
                        "Line {}   emits {{ {}{} }}\n    {advice}",
                        event.line, declared.topic, payload
                    ),
                    matches,
                );
            }
            (_, None) => check(
                "emits",
                "event before trap".into(),
                Bool::from_bool(state.events.is_empty()),
            ),
            (None, Some(_)) => check(
                "emits",
                "undeclared event".into(),
                Bool::from_bool(state.events.is_empty()),
            ),
        }
    }

    fn obligations(&self, domain: &Domain, s: &Outcome) -> Vec<(Check<'_>, Bool)> {
        let mut checks = vec![(
            Check::Rule("invalid ledger access or value".into()),
            s.accesses_ok.clone(),
        )];
        self.check_effects(s, &mut checks);
        if let Some(partition) = &domain.partition {
            checks.push((
                Check::Rule("requires and traps_if overlap or leave a gap".into()),
                partition.clone(),
            ));
        }
        match &s.result {
            None => {
                checks.push((
                    Check::Rule("write before trap".into()),
                    Bool::from_bool(s.writes.is_empty()),
                ));
                checks.push((
                    Check::Rule("unexpected trap under requires".into()),
                    domain.succeeds.not(),
                ));
            }
            Some(result) => {
                // These safety checks also apply outside the success domain.
                checks.push((
                    Check::Rule("accepted malformed argument".into()),
                    self.valid_args.clone(),
                ));
                checks.push((
                    Check::Rule("accepted malformed storage read".into()),
                    s.invalid_read.not(),
                ));
                checks.push((
                    Check::Rule("malformed returned u32".into()),
                    canonical(result),
                ));
                for (clause, trap) in self.clauses(Kind::TrapsIf).zip(&domain.traps) {
                    checks.push((
                        Check::Clause(clause),
                        Bool::and(&[&domain.valid, trap]).not(),
                    ));
                }
                for (key, code) in &self.keys {
                    if self.final_keys.contains(code) {
                        let slot = &s.slots[code];
                        checks.push((
                            Check::Rule(format!("missing or invalid final '{key}'")),
                            domain
                                .succeeds
                                .implies(Bool::and(&[&slot.present, &canonical(&slot.raw)])),
                        ));
                    }
                }
                for clause in self.clauses(Kind::Ensures) {
                    checks.push((
                        Check::Clause(clause),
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
                    return Ok(solver.get_model().ok_or("missing counterexample model")?);
                }
            }
        }
        Ok(initial)
    }

    // Only claim an expected return value when the equality determines it
    // from inputs alone. Other clauses can constrain final storage or ranges.
    fn expected_result(&self, clause: &Clause) -> Option<BV> {
        if clause.op != crate::spec::Comparison::Eq {
            return None;
        }
        let terms = match (clause.left.as_slice(), clause.right.as_slice()) {
            ([Term::Name(name)], terms) | (terms, [Term::Name(name)]) if name == "result" => terms,
            _ => return None,
        };
        if terms
            .iter()
            .any(|term| matches!(term, Term::Name(n) if !self.contract.args.contains(n)))
        {
            return None;
        }
        Some(self.sum(terms, None))
    }

    fn witness(&self, model: &Model, paths: &[Outcome], domain: &Domain, focused: bool) -> String {
        let mut example = Counterexample::new(model);
        for (name, word) in self.contract.args.iter().zip(&self.args) {
            example.argument(name, word);
        }
        for (name, code) in &self.keys {
            example.initial(name, &self.before[code]);
        }
        // Branches split on complementary conditions, so a concrete
        // input selects at most one execution. Even a trace missing its
        // failed clause can report the observed result and effects.
        for state in paths {
            if !example.holds(&state.path) {
                continue;
            }
            let failed = self
                .obligations(domain, state)
                .into_iter()
                .filter_map(|(check, condition)| (!example.holds(&condition)).then_some(check))
                .collect::<Vec<_>>();
            if focused {
                example.legend();
                for (line, text, violated) in conditions(self.contract, &failed) {
                    example.condition(line, text, violated);
                }
            }
            let multiple = failed.len() > 1;
            for check in failed {
                match check {
                    Check::Rule(reason) | Check::Effect(_, reason) => example.reason(reason),
                    Check::Clause(clause) if clause.kind == Kind::TrapsIf => {
                        if !focused {
                            example.reason(format!("{} (expected a trap)", render(clause)));
                        }
                    }
                    Check::Clause(clause) => {
                        if !focused {
                            example.reason(render(clause));
                        }
                        if let Some(value) = self
                            .expected_result(clause)
                            .and_then(|v| example.number(&v))
                        {
                            let label = if multiple {
                                format!("Expected result (line {})", clause.line)
                            } else {
                                "Expected result".to_owned()
                            };
                            example.value(label, value);
                        }
                    }
                }
            }
            if self.owner.is_some() || !state.authorizations.is_empty() {
                example.value("Auth calls", state.authorizations.len());
                if state.late_auth {
                    example.value("Authorization", "after a write or event");
                }
            }
            if self.contract.effects.emits.is_some() || !state.events.is_empty() {
                example.value("Events", state.events.len());
                for (topic, data) in &state.events {
                    example.event(&symbol_name(*topic), data);
                }
            }
            example.outcome(state, self.keys.iter().map(|(&name, &code)| (name, code)));
            break;
        }
        example.render(&self.contract.name)
    }

    fn prove(&self, module: &Module<'_>, hash: &str, focused: bool) -> Result<Proof> {
        let name = &self.contract.name;
        let domain = self.domain()?;
        let paths = module.paths_with_owner(name, &self.args, &self.before, self.owner)?;
        let violation = counterexample(&paths, |state| {
            let checks = self.obligations(&domain, state);
            Bool::and(&checks.iter().map(|(_, expr)| expr).collect::<Vec<_>>())
        });
        let solver = solver_for(&violation)?;
        let query = smt_query(&solver, name, hash);
        if satisfiable(&solver, name)? {
            return Err(self
                .witness(&self.simple_model(&solver)?, &paths, &domain, focused)
                .into());
        }
        Ok(Proof {
            query,
            paths: paths.len(),
            partial: domain.partition.is_none() && domain.partial,
        })
    }
}

/// Constructors are verified separately from u32 exports. The only permitted
/// effect is storing exactly the supplied Address under the declared key.
fn prove_constructor(module: &Module<'_>, key: &str, hash: &str) -> Result<Proof> {
    let code = symbol(key);
    let address = BV::new_const("constructor_address", 64);
    let valid = super::machine::address(&address);
    let empty = Storage::from([(
        code,
        Slot {
            present: Bool::from_bool(false),
            raw: BV::from_u64(0, 64),
        },
    )]);
    let name = "__constructor";
    let paths =
        module.paths_with_owner(name, std::slice::from_ref(&address), &empty, Some(code))?;
    let violation = counterexample(&paths, |state| {
        let clean = Bool::from_bool(state.authorizations.is_empty() && state.events.is_empty());
        let outcome = match &state.result {
            None => Bool::and(&[valid.not(), Bool::from_bool(state.writes.is_empty())]),
            Some(result) => Bool::and(&[
                valid.clone(),
                Bool::from_bool(state.writes == [code]),
                state.slots[&code].present.clone(),
                state.slots[&code].raw.eq(&address),
                result.eq(2u64),
            ]),
        };
        Bool::and(&[&state.accesses_ok, &clean, &outcome])
    });
    let solver = solver_for(&violation)?;
    let query = smt_query(&solver, name, hash);
    if satisfiable(&solver, name)? {
        return Err(format!("  ✗ {name:<20}  Verification failed\n\n    Store the supplied Address once in '{key}' and return Void.").into());
    }
    Ok(Proof {
        query,
        paths: paths.len(),
        partial: false,
    })
}

struct Domain {
    valid: Bool,
    succeeds: Bool,
    partition: Option<Bool>,
    traps: Vec<Bool>,
    partial: bool,
}

struct Proof {
    query: String,
    paths: usize,
    partial: bool,
}

/// Check silently when looking for a counterexample to an open source proof.
pub fn verify(wasm: &[u8], contracts: &[Contract], output: Option<&Path>) -> Result<()> {
    verify_all(wasm, contracts, super::Scope::Contract(output), None)
}

pub fn verify_with_report(
    wasm: &[u8],
    contracts: &[Contract],
    output: Option<&Path>,
    report: Report,
) -> Result<()> {
    verify_all(
        wasm,
        contracts,
        super::Scope::Contract(output),
        Some(report),
    )
}

pub(crate) fn verify_all(
    wasm: &[u8],
    contracts: &[Contract],
    scope: super::Scope<'_>,
    report: Option<Report>,
) -> Result<()> {
    if contracts.iter().any(|c| c.typed.is_some()) {
        return crate::soroban::verify(wasm, contracts, scope, report);
    }
    super::validate_contracts(contracts, scope.target())?;
    let signatures = contracts
        .iter()
        .map(|c| (c.name.as_str(), c.args.as_slice()))
        .collect::<Vec<_>>();
    let module = super::decode(wasm, &signatures)?;
    let hash = digest(wasm);
    if let Some(report) = report {
        report.module(&hash, wasm.len());
    }
    let mut proofs = Vec::new();
    for contract in contracts
        .iter()
        .filter(|c| scope.target().is_none_or(|name| name == c.name))
    {
        let proof = if contract.name == "__constructor" {
            prove_constructor(&module, &contract.args[0], &hash)?
        } else {
            Inputs::new(contract).prove(&module, &hash, scope.target().is_some())?
        };
        proofs.push((contract, proof));
    }
    if proofs.is_empty() {
        return Err("No selected entry in the Wasm specification.".into());
    }
    if let super::Scope::Contract(Some(dir)) = scope {
        fs::create_dir_all(dir)?;
        for (contract, proof) in &proofs {
            fs::write(dir.join(format!("{}.smt2", contract.name)), &proof.query)?;
        }
        let mut manifest = serde_json::to_string_pretty(contracts)?;
        manifest.push('\n');
        fs::write(dir.join("spec.json"), manifest)?;
    }
    // A later failure must never leave a partial list of green checkmarks.
    if let Some(report) = report {
        for (contract, proof) in proofs {
            report.function(contract, proof.paths, proof.partial);
            for (line, text, _) in conditions(contract, &[]) {
                crate::report::condition(line, text);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/internal/diagnostics.rs"]
mod diagnostics_tests;
