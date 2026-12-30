//! Portable model replay. Reconstruct the transition from the artifact.
//! The file supplies integer observations only, never a query or code.
use super::*;
use crate::verifier::{digest, Result as Check};
use serde::{Deserialize, Serialize};
use std::{fmt, io::Write, path::Path};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    format: u32,
    wasm_sha256: String,
    specification_sha256: String,
    unit: String,
    token: bool,
    failed: Vec<(usize, String)>,
    observations: Vec<(String, String)>,
}

/// A satisfying model for a local counterexample. Addresses and aggregate
/// handles are symbolic identifiers. An input need not have a ledger history.
#[derive(Debug)]
pub struct Violation {
    message: String,
    case: Case,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Violation {}

fn spec(checks: &Checks) -> Check<String> {
    Ok(digest(&serde_json::to_vec(&checks.contracts)?))
}

impl Violation {
    pub fn save(&mut self, checks: &Checks, file: &Path) -> Check<()> {
        self.case.specification_sha256 = spec(checks)?;
        let data = serde_json::to_string_pretty(&self.case)?;
        let mut output = std::fs::File::create_new(file)?;
        writeln!(output, "{data}")?;
        Ok(())
    }
}

fn bit(test: &Bool) -> Int {
    test.ite(&Int::from(1), &Int::from(0))
}

impl Execution<'_> {
    // Preserve the individual fields of typed record keys and values.
    // A symbolic object number by itself cannot reconstruct a grant.
    pub(super) fn parts(&self, v: &Value) -> Vec<(String, Ty, Int)> {
        let fields = match &v.ty {
            Ty::Named(name) => match self.program.defs.types.get(name) {
                Some(Data::Struct(fields)) => fields.clone(),
                _ => return vec![],
            },
            Ty::Tuple(items) => items
                .iter()
                .enumerate()
                .map(|(n, t)| (n.to_string(), t.clone()))
                .collect(),
            _ => return vec![],
        };
        fields
            .into_iter()
            .map(|(key, ty)| {
                let projection = execute::field(v, &key);
                (key, ty, projection)
            })
            .collect()
    }

    fn observations(&self) -> Vec<(String, Int)> {
        let mut fields = vec![];
        let args = &self.program.defs.functions[&self.method.name].args;
        for (i, v) in self.args.iter().enumerate() {
            let id = args
                .get(i)
                .map(|a| a.0.clone())
                .unwrap_or_else(|| format!("item{i}"));
            fields.push((format!("arg {id} {:?}", v.ty), v.raw.clone()));
            for (field, _, value) in self.parts(v) {
                fields.push((format!("arg {id}.{field}"), value));
            }
        }
        for id in &self.environment {
            fields.push((id.clone(), Int::new_const(id.as_str())));
        }
        let mut replies = self.responses.iter();
        for (i, e) in self.effects.iter().chain(&self.spec_reads).enumerate() {
            let on = all(&[e.active.clone(), all(&self.guards[..e.prefix])]);
            let source = if i < self.effects.len() {
                "request"
            } else {
                "observation"
            };
            let label = format!("{source} {i} {:?}", e.op);
            fields.push((format!("{label} active"), bit(&on)));
            let observed = |term: &Int| on.ite(term, &Int::from(0));
            for (j, v) in e.args.iter().enumerate() {
                fields.push((format!("{label} {j} {:?}", v.ty), observed(&v.raw)));
                for (field, _, value) in self.parts(v) {
                    fields.push((format!("{label} {j}.{field}"), observed(&value)));
                }
            }
            if let Op::Storage(key, _) = &e.op {
                let keys = &e.args[..self.program.defs.storage[key].keys.len()];
                let data = Value::atom(
                    self.program.defs.storage[key].value.clone(),
                    function(&format!("initial_{key}"), keys),
                );
                let present = function(&format!("has_{key}"), keys).eq(1);
                for (field, _, value) in self.parts(&data) {
                    fields.push((
                        format!("{label} initial.{field}"),
                        observed(&present.ite(&value, &Int::from(0))),
                    ));
                }
                for field in ["has", "initial", "live_until"] {
                    fields.push((
                        format!("{label} {field}"),
                        observed(&function(&format!("{field}_{key}"), keys)),
                    ));
                }
            }
            if let Op::External(_) = &e.op {
                fields.push((
                    format!("{label} reply"),
                    observed(&replies.next().unwrap().raw),
                ));
            }
        }
        for (i, f) in self.failures.iter().enumerate() {
            let occurs = all(&[all(&self.guards[..f.prefix]), f.active.clone()]);
            fields.push((format!("failure {i}"), occurs.ite(&f.word, &Int::from(0))));
        }
        fields.push(("local success".into(), bit(&all(&self.guards))));
        fields.push(("raw result".into(), self.result.raw.clone()));
        for (i, condition) in self.claims.iter().enumerate() {
            fields.push((format!("postcondition {i}"), condition.raw.clone()));
        }
        fields
    }

    pub(super) fn violation(&self, model: &z3::Model, focused: bool, hash: &str) -> Violation {
        let failed = self
            .obligations
            .iter()
            .enumerate()
            .filter(|(_, q)| model.eval(&q.holds, true).unwrap().as_bool() == Some(false))
            .map(|(i, q)| (i, q.label.clone()))
            .collect();
        let observations = self
            .observations()
            .into_iter()
            .map(|(id, value)| {
                let text = model.eval(&value, true).unwrap().to_string();
                let number = text
                    .strip_prefix("(- ")
                    .and_then(|s| s.strip_suffix(')'))
                    .map_or_else(|| text.clone(), |n| format!("-{n}"));
                (id, number)
            })
            .collect();
        Violation {
            message: self.describe(model, focused),
            case: Case {
                format: 1,
                wasm_sha256: hash.to_owned(),
                specification_sha256: String::new(),
                token: self.token,
                unit: obligation_name(self.method, self.item.is_some()),
                failed,
                observations,
            },
        }
    }
}

// Export only cases that need no fictional host replies, ledger rows,
// constructor calls or account identities. A generated test is a recipe.
// Its assertions check the real host result against the symbolic one.
fn scalar_body(steps: &[Step]) -> Check<()> {
    for step in steps {
        match step {
            Step::Get(_)
            | Step::Set(_)
            | Step::Drop
            | Step::Return
            | Step::Leave(_)
            | Step::Result => {}
            Step::Block(block) | Step::Old(block) => scalar_body(block)?,
            Step::If(yes, no) => {
                scalar_body(yes)?;
                scalar_body(no)?;
            }
            Step::Call(c)
                if matches!(
                    &c.op,
                    Op::Literal(_)
                        | Op::Arithmetic(_)
                        | Op::Guard(..)
                        | Op::Assert
                        | Op::Check
                        | Op::Representation
                        | Op::Convert
                        | Op::IntCast
                ) => {}
            _ => return Err(format!("host replay cannot reproduce {step:?} independently").into()),
        }
    }
    Ok(())
}

fn rust_value(model: &z3::Model, v: &Value) -> Check<String> {
    let n = model.eval(&v.raw, true).unwrap();
    if v.ty == Ty::Bool {
        return Ok((n.as_i64() == Some(1)).to_string());
    }
    if !matches!(
        v.ty,
        Ty::I32 | Ty::U32 | Ty::I64 | Ty::U64 | Ty::I128 | Ty::U128
    ) {
        return Err("host replay needs integer or boolean arguments and return value".into());
    }
    let s = n.to_string();
    let signed = s
        .strip_prefix("(- ")
        .and_then(|s| s.strip_suffix(')'))
        .map(|v| format!("-{v}"))
        .unwrap_or(s);
    Ok(format!("{signed}{}", analysis::spelling(&v.ty)))
}

impl Execution<'_> {
    fn host_test(&self, model: &z3::Model, wasm: &[u8]) -> Check<String> {
        if self.program.defs.functions.contains_key("__constructor")
            || self.item.is_some()
            || self.args.len() > 13
            || model.eval(&all(&self.guards), true).unwrap().as_bool() != Some(true)
        {
            return Err("host replay needs a successful scalar call without a constructor or host dependencies".into());
        }
        scalar_body(&self.method.code)?;
        for rule in &self.method.rules {
            scalar_body(&rule.condition)?;
            for event in &rule.effects {
                scalar_body(&event.when)?;
                scalar_body(&event.args)?;
            }
        }
        let args = self
            .args
            .iter()
            .map(|v| rust_value(model, v))
            .collect::<Check<Vec<_>>>()?;
        let tuple = if args.is_empty() {
            String::new()
        } else {
            format!("{},", args.join(", "))
        };
        let result = rust_value(model, &self.result)?;
        let ty = analysis::spelling(&self.result.ty);
        let name = &self.method.name;
        Ok(format!(
            r#"// Model replay for Wasm {hash}. Run as an SDK integration test with testutils.
#[test]
fn reproduce_counterexample() {{
    use soroban_sdk::{{Env, IntoVal, Symbol}};
    let env = Env::default();
    let bytes: &[u8] = &{wasm:?};
    let contract = env.register(bytes, ());
    let actual = env.invoke_contract::<{ty}>(
        &contract, &Symbol::new(&env, {name:?}), ({tuple}).into_val(&env));
    assert_eq!(actual, {result});
}}
"#,
            hash = digest(wasm)
        ))
    }
}

impl Checks {
    /// Replay a negative regression. A successful replay still means that
    /// the contract failed verification, never that a property was proved.
    pub fn replay_case(&self, wasm: &[u8], path: &Path, host_test: Option<&Path>) -> Check<String> {
        let case: Case = serde_json::from_slice(&std::fs::read(path)?)?;
        if case.format != 1
            || case.wasm_sha256 != digest(wasm)
            || case.specification_sha256 != spec(self)?
            || case.failed.is_empty()
        {
            return Err("counterexample does not match this Wasm and specification".into());
        }
        let mut p = super::super::prepared(&self.contracts)?;
        backend::decode(&mut p, wasm)?;
        let entries = scope::plan(&p, self.target.as_deref())?;
        let units = iteration::units(&p, &entries.entries)?;
        let unit = units
            .iter()
            .find(|u| obligation_name(&u.method, u.item.is_some()) == case.unit)
            .ok_or("unknown counterexample unit")?;
        let mut x = Execution::run(&p, &unit.method, unit.item)?;
        x.check_invariants()?;
        if case.token {
            super::super::review::profile::check(&p, "sep41@0.5.2")?;
            x.token_profile();
        }
        let fields = x.observations();
        if fields.len() != case.observations.len() {
            return Err("incomplete observation set".into());
        }
        let mut pins = vec![];
        for ((id, expr), (key, text)) in fields.into_iter().zip(case.observations) {
            let digits = text.strip_prefix('-').unwrap_or(&text);
            if id != key || digits.is_empty() || !digits.bytes().all(|d| d.is_ascii_digit()) {
                return Err(format!("invalid observation {key}").into());
            }
            pins.push(expr.eq(text.parse::<Int>().map_err(|_| "invalid solver integer")?));
        }
        for (i, label) in case.failed {
            let law = x
                .obligations
                .get(i)
                .filter(|q| q.label == label)
                .ok_or("unknown obligation")?;
            pins.push(law.holds.not());
        }
        let solver = solve::solver(&x.domain, &all(&pins))?;
        if !x.lookups.reachable(&solver, &case.unit)? {
            return Err("observations do not reproduce the reported violation".into());
        }
        let model = solver.get_model().unwrap();
        if let Some(file) = host_test {
            let source = x.host_test(&model, wasm)?;
            std::fs::File::create_new(file)?.write_all(source.as_bytes())?;
        }
        Ok(x.describe(&model, true))
    }
}
