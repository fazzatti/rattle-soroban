//! Link a closed, acyclic group of verified modules. All three roles see
//! the same transaction journal. A direct call executes the callee body on
//! the caller's staged state and propagates the first failure. Unknown
//! targets and fallible dispatch have no summary in this profile.
mod archive;
mod scenario;
#[cfg(test)]
#[path = "../../../tests/internal/linked.rs"]
mod tests;
mod trace;

use super::*;
use crate::verifier::{digest, Result as Check};
use serde::Deserialize;
use std::{fs, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    source: String,
    source_sha256: String,
    wasm_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    profile: String,
    protocol: u32,
    vault: Pin,
    asset: Pin,
    policy: Pin,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Role {
    Vault,
    Asset,
    Policy,
}
use Role::*;

impl Role {
    fn address(self) -> Value {
        Value::atom(Ty::Address, Int::new_const(format!("role_{self:?}")))
    }
}

struct Modules {
    vault: Program,
    asset: Program,
    policy: Program,
}

impl Modules {
    fn get(&self, role: Role) -> &Program {
        match role {
            Vault => &self.vault,
            Asset => &self.asset,
            Policy => &self.policy,
        }
    }

    fn key(&self, role: Role, name: &str) -> Res<String> {
        let mut matches = self
            .get(role)
            .defs
            .storage
            .iter()
            .filter(|(id, s)| match &s.layout {
                KeyLayout::Declared => **id == name,
                KeyLayout::Symbol(n) | KeyLayout::Tagged(n) => n == name,
                _ => false,
            });
        let (key, slot) = matches
            .next()
            .ok_or_else(|| format!("{role:?}: missing {name}"))?;
        if matches.next().is_some() || !matches!(slot.domain, 1 | 2) {
            return Err(format!("{role:?}: ambiguous or temporary {name}"));
        }
        Ok(key.clone())
    }
}

/// A successful report requires the three lifted checks, the linked
/// transition proof and three completed source theorems in this run.
pub fn verify(manifest: &Path, verbose: bool, directory: Option<&Path>) -> Check<Vec<String>> {
    if directory.is_some_and(Path::exists) {
        return Err("Choose a new directory for linked proof files.".into());
    }
    let path = manifest.canonicalize()?;
    let root = path.parent().ok_or("missing link directory")?;
    let manifest_text = fs::read_to_string(&path)?;
    let config: Manifest = toml::from_str(&manifest_text)?;
    if config.profile != "regulated-vault@1" || config.protocol != 30 {
        return Err("expected regulated-vault@1 under protocol 30".into());
    }
    let mut report = vec![];
    let mut models = vec![];
    let mut load = |role, pin: Pin| -> Check<Program> {
        let path = root.join(&pin.source).canonicalize()?;
        if !path.starts_with(root) || Path::new(&pin.source).is_absolute() {
            return Err("linked sources must be local to the manifest directory".into());
        }
        let source = fs::read_to_string(&path)?;
        if digest(source.as_bytes()) != pin.source_sha256 {
            return Err(
                format!("{role:?} source changed. Review and rebind this dependency.").into(),
            );
        }
        let module = crate::compile_for(&source, true, crate::OptimizationGoal::Cpu)?;
        if digest(&module.wasm) != pin.wasm_sha256 {
            return Err(
                format!("{role:?} Wasm changed. Review and rebind this dependency.").into(),
            );
        }
        let checks = module.checks.unwrap();
        let mut p = super::super::prepared(&checks.contracts)?;
        checks.verify_wasm(&module.wasm, None, None)?;
        backend::decode(&mut p, &module.wasm)?;
        report.push(format!(
            "{role:?} · Wasm {} · ABI {} · model {}",
            pin.wasm_sha256,
            digest(&abi::encode(&p)),
            digest(checks.rattle_source.as_bytes())
        ));
        models.push((format!("{role:?}").to_lowercase(), checks, module.wasm));
        Ok(p)
    };
    let modules = Modules {
        vault: load(Vault, config.vault)?,
        asset: load(Asset, config.asset)?,
        policy: load(Policy, config.policy)?,
    };
    let steps = scenario::prove(&modules, &mut report)?;
    let mut proved = vec![];
    for (name, checks, wasm) in models {
        let theorem = crate::prover::prove(&checks.rattle_source, verbose)?.require()?;
        proved.push((name, checks, wasm, theorem));
    }
    if let Some(dir) = directory {
        fs::create_dir_all(dir.parent().unwrap_or(Path::new(".")))?;
        fs::create_dir(dir)?;
        for (name, checks, wasm, theorem) in proved {
            let review = checks.review(&wasm, None, None)?;
            review.verify(&theorem, &checks, &wasm, Some(&dir.join(&name)), None)?;
            fs::write(dir.join(format!("{name}.wasm")), wasm)?;
        }
        archive::save(dir, &manifest_text, steps, &report)?;
    }
    Ok(report)
}

struct Log {
    role: Role,
    effect: Effect,
}

/// One journal includes both policy roles. Only completed invocations
/// can add rows to the next transaction's initial state.
pub(super) struct World<'a> {
    modules: &'a Modules,
    journal: Vec<Log>,
    pub(super) role: Role,
    offset: usize,
    routes: Vec<Bool>,
}

impl World<'_> {
    pub(super) fn address(&self) -> Value {
        self.role.address()
    }

    pub(super) fn record(&mut self, prefix: usize, active: &Bool, op: &Op, args: &[Value]) {
        self.journal.push(Log {
            role: self.role,
            effect: Effect {
                prefix: self.offset + prefix,
                active: active.clone(),
                op: op.clone().into_effect(),
                args: args.to_vec(),
            },
        });
    }

    pub(super) fn read(&self, key: &str, keys: &[Value]) -> (Value, Value) {
        self.lookup(self.role, key, keys, self.journal.len())
    }

    fn lookup(&self, role: Role, key: &str, keys: &[Value], end: usize) -> (Value, Value) {
        let ty = &self.modules.get(role).defs.storage[key].value;
        let mut present = boolean(false);
        let mut value = Value::atom(ty.clone(), Int::from(0));
        for log in &self.journal[..end] {
            let e = &log.effect;
            let Op::Storage(k, method) = &e.op else {
                continue;
            };
            if log.role != role || k != key || !matches!(method.as_str(), "set" | "remove") {
                continue;
            }
            let hit = all(&[e.active.clone(), execute::same_key(keys, &e.args)]);
            present = hit.ite(&boolean(method == "set"), &present);
            if let Some(new) = e.args.get(keys.len()) {
                value = Value::choose(&hit, new, &value);
            }
        }
        (Value::boolean(present), value)
    }

    // Project staged requests into the committed journal using the *actual*
    // exit guard. Check every touched key, including presence, before the
    // failed suffix can be discarded. Untouched keys have no updates.
    fn rollback_checks(&mut self, begin: usize, committed: &Bool) -> Vec<(String, Bool)> {
        for log in &mut self.journal[begin..] {
            log.effect.active = all(&[log.effect.active.clone(), committed.clone()]);
        }
        let mut checks = vec![];
        for log in &self.journal[begin..] {
            let e = &log.effect;
            if matches!(e.op.category(), "modifies" | "emits") {
                checks.push((
                    format!("no committed {:?} {:?}", log.role, e.op),
                    e.active.not(),
                ));
            }
            if let Op::Storage(key, method) = &e.op {
                if matches!(method.as_str(), "set" | "remove") {
                    let n = self.modules.get(log.role).defs.storage[key].keys.len();
                    let at = |limit| self.lookup(log.role, key, &e.args[..n], limit);
                    let (had, old) = at(begin);
                    let (has, current) = at(self.journal.len());
                    checks.push((
                        format!("rollback of {:?} {key}", log.role),
                        all(&[had.eq(&has), had.test().implies(old.eq(&current))]),
                    ));
                }
            }
        }
        checks
    }

    fn seed(&mut self, role: Role, name: &str, keys: &[Value], value: Value) -> Res<()> {
        let k = self.modules.key(role, name)?;
        let slot = &self.modules.get(role).defs.storage[&k];
        if !keys.iter().map(|v| &v.ty).eq(&slot.keys) || value.ty != slot.value {
            return Err(format!("{role:?}: incompatible {name} binding"));
        }
        self.role = role;
        let mut args = keys.to_vec();
        args.push(value);
        self.record(0, &boolean(true), &Op::Storage(k, "set".into()), &args);
        Ok(())
    }
}

fn entry<'a>(p: &'a Program, name: &str, args: &mut [Value]) -> Res<&'a Method> {
    let m = p
        .methods
        .iter()
        .find(|m| m.name == name && p.defs.functions[name].public)
        .ok_or_else(|| format!("missing linked export {name}"))?;
    let sig = &p.defs.functions[name];
    if sig.args.len() != args.len() || m.iteration.is_some() {
        return Err(format!("unsupported linked arity or iteration in {name}"));
    }
    for ((_, expected), input) in sig.args.iter().zip(args) {
        if expected == &Ty::MuxedAddress && input.ty == Ty::Address {
            let mut plain = Value::atom(Ty::MuxedAddress, input.raw.clone());
            plain.term = Rc::new(Term::Wrapped(input.clone()));
            *input = plain;
        }
        if &input.ty != expected {
            return Err(format!(
                "{name}: incompatible linked argument, expected {expected:?}"
            ));
        }
    }
    Ok(m)
}

impl<'a> Execution<'a> {
    // Each child returns an inlined, sequential guard prefix. Even when a
    // callee fails, no later request or write is observable past that guard.
    pub(super) fn linked_call(
        &mut self,
        call: &Invocation,
        args: &[Value],
        active: &Bool,
    ) -> Res<Value> {
        if active.simplify().as_bool() == Some(false) {
            return Ok(Value::atom(call.output.clone(), Int::from(0)));
        }
        let mut world = self.linked.take().unwrap();
        let caller = world.role;
        let start = world.offset;
        let name = call.method.as_deref().unwrap_or("");
        let callee = match (caller, name, call.fallible) {
            (Vault, "balance" | "transfer", false) => Asset,
            (Asset, "verify_identity" | "transferred", false) => Policy,
            _ => {
                return Err(format!(
                    "{caller:?}: unbound, fallible or circular call to {name}"
                ))
            }
        };
        let target = callee.address();
        world.routes.push(active.implies(target.eq(&args[0])));
        let p = world.modules.get(callee);
        let mut inputs = args[1..].to_vec();
        let method = entry(p, name, &mut inputs)?;
        if p.defs.functions[name].ret != call.output {
            return Err(format!("incompatible return type for {name}"));
        }
        for arg in &inputs {
            if let Ty::Named(n) = &arg.ty {
                if !matches!(n.as_str(), "AccountSnapshot" | "TransferKind")
                    || self.program.defs.types.get(n) != p.defs.types.get(n)
                {
                    return Err(format!("incompatible linked record {n}"));
                }
            }
        }
        world.role = callee;
        world.offset += self.guards.len();
        let mut child = Execution::new(p, method, None, None);
        child.args = inputs.clone();
        child.linked = Some(world);
        child.fresh = self.fresh;
        let result = child.invoke(method, inputs, active.clone())?;
        let error = child.has_wire_tag(&result, &Ty::Error);
        if error.simplify().as_bool() != Some(false) {
            return Err(format!("unsupported linked result error in {name}"));
        }
        self.fresh = child.fresh;
        for mut failure in child.failures {
            failure.prefix += self.guards.len();
            self.failures.push(failure);
        }
        self.guards.extend(child.guards);
        self.domain.extend(child.domain);
        let mut world = child.linked.unwrap();
        world.offset = start;
        world.role = caller;
        self.linked = Some(world);
        Ok(result)
    }
}
