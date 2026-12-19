//! Symbolic execution of validated integer Wasm with Soroban instance storage.
//! Values on the stack retain their actual Wasm widths throughout execution.
use super::wasm::{Host, Module};
use super::{require, Result};
use std::collections::BTreeMap;
use wasmparser::Operator;
use z3::ast::{Ast, Bool, BV};

const MAX_PATHS: usize = 4096;

pub fn pack(value: &BV) -> BV {
    value.concat(BV::from_u64(4, 32))
}

pub fn canonical(word: &BV) -> Bool {
    word.extract(31, 0).eq(4u64)
}

fn boolean(condition: Bool) -> BV {
    condition.ite(&BV::from_u64(1, 32), &BV::from_u64(0, 32))
}

#[derive(Clone)]
pub struct Slot {
    pub present: Bool,
    pub raw: BV,
}

pub type Storage = BTreeMap<u64, Slot>;

/// One terminal state. A missing result means the Wasm executed unreachable.
/// Writes record attempted puts in order, including any before a trap.
#[derive(Clone)]
pub struct Outcome {
    pub path: Bool,
    pub result: Option<BV>,
    pub slots: Storage,
    pub accesses_ok: Bool,
    pub invalid_read: Bool,
    pub writes: Vec<u64>,
}

#[derive(Clone)]
struct State {
    stack: Vec<BV>,
    locals: Vec<BV>,
    out: Outcome,
}

impl State {
    fn pop(&mut self) -> Result<BV> {
        self.stack
            .pop()
            .ok_or_else(|| "missing Wasm operand".into())
    }

    fn ledger(&mut self, call: Host) -> Result<()> {
        let kind = self.pop()?;
        let new = (call == Host::Put).then(|| self.pop()).transpose()?;
        let key = self
            .pop()?
            .simplify()
            .as_u64()
            .ok_or("dynamic storage key")?;
        let s = &mut self.out;
        // A bad access makes the path a counterexample. Keep a dummy value
        // so we can report the actual input even for a wrong key.
        s.accesses_ok = Bool::and(&[
            &s.accesses_ok,
            &Bool::from_bool(s.slots.contains_key(&key)),
            &kind.eq(2u64),
        ]);
        let slot = s.slots.entry(key).or_insert_with(|| Slot {
            present: Bool::from_bool(false),
            raw: BV::from_u64(0, 64),
        });
        let result = match call {
            Host::Has => slot.present.ite(&BV::from_u64(1, 64), &BV::from_u64(0, 64)),
            Host::Get => {
                s.accesses_ok = Bool::and(&[&s.accesses_ok, &slot.present]);
                s.invalid_read = Bool::or(&[&s.invalid_read, &canonical(&slot.raw).not()]);
                slot.raw.clone()
            }
            Host::Put => {
                let raw = new.ok_or("missing storage value")?;
                s.accesses_ok = Bool::and(&[&s.accesses_ok, &canonical(&raw)]);
                *slot = Slot {
                    present: Bool::from_bool(true),
                    raw,
                };
                s.writes.push(key);
                BV::from_u64(2, 64) // Soroban Void
            }
        };
        self.stack.push(result);
        Ok(())
    }

    fn binary(&mut self, op: &Operator<'_>) -> Result<()> {
        use Operator::*;
        let b = self.pop()?;
        let a = self.pop()?;
        let result = match op {
            I32Eq | I64Eq => boolean(a.eq(&b)),
            I32Ne | I64Ne => boolean(a.eq(&b).not()),
            I64LtU => boolean(a.bvult(&b)),
            I64GtU => boolean(a.bvugt(&b)),
            I64LeU => boolean(a.bvule(&b)),
            I64GeU => boolean(a.bvuge(&b)),
            I64Add => a.bvadd(&b),
            I64And => a.bvand(&b),
            I64Or => a.bvor(&b),
            // Wasm masks shift counts, while SMT bit-vector shifts do not.
            I64Shl => a.bvshl(b.bvand(63u64)),
            I64ShrU => a.bvlshr(b.bvand(63u64)),
            _ => return Err(format!("unmodeled instruction {op:?}").into()),
        };
        self.stack.push(result);
        Ok(())
    }
}

impl Module<'_> {
    /// Explore both arms of every conditional without assuming that either
    /// is feasible. The path limit rejects a module instead of truncating it.
    pub fn paths(&self, name: &str, args: &[BV], slots: &Storage) -> Result<Vec<Outcome>> {
        use Operator::*;
        let f = &self.functions[*self.exports.get(name).ok_or("unknown export")?];
        require(
            args.len() == f.arity && args.iter().all(|a| a.get_size() == 64),
            "invalid argument widths",
        )?;
        require(
            slots.values().all(|s| s.raw.get_size() == 64),
            "invalid storage width",
        )?;
        let mut locals = args.to_vec();
        locals.extend(f.locals.iter().map(|&w| BV::from_u64(0, w)));
        let start = State {
            stack: Vec::new(),
            locals,
            out: Outcome {
                path: Bool::from_bool(true),
                slots: slots.clone(),
                accesses_ok: Bool::from_bool(true),
                invalid_read: Bool::from_bool(false),
                writes: Vec::new(),
                result: None,
            },
        };
        let mut pending = vec![(0usize, start)];
        let mut paths = Vec::new();
        while let Some((mut pc, mut state)) = pending.pop() {
            while let Some(op) = f.ops.get(pc) {
                let at = pc;
                pc += 1;
                match *op {
                    If { .. } => {
                        require(
                            paths.len() + pending.len() + 2 <= MAX_PATHS,
                            "exceeded 4096 symbolic paths",
                        )?;
                        let is_zero = state.pop()?.eq(0u64);
                        let mut no = state.clone();
                        no.out.path = Bool::and(&[&state.out.path, &is_zero]);
                        pending.push((f.jump[&at], no));
                        state.out.path = Bool::and(&[&state.out.path, &is_zero.not()]);
                    }
                    Else => pc = f.jump[&at],
                    Nop | End => {}
                    Unreachable => break,
                    Call { function_index } => {
                        state.ledger(self.imports[function_index as usize])?
                    }
                    I32Const { value } => state.stack.push(BV::from_i64(value.into(), 32)),
                    I64Const { value } => state.stack.push(BV::from_i64(value, 64)),
                    Drop => {
                        state.pop()?;
                    }
                    LocalGet { local_index } => {
                        state.stack.push(state.locals[local_index as usize].clone())
                    }
                    LocalSet { local_index } => state.locals[local_index as usize] = state.pop()?,
                    LocalTee { local_index } => {
                        state.locals[local_index as usize] = state
                            .stack
                            .last()
                            .ok_or("missing local.tee operand")?
                            .clone();
                    }
                    I32WrapI64 => {
                        let a = state.pop()?;
                        state.stack.push(a.extract(31, 0));
                    }
                    I32Eqz | I64Eqz => {
                        let a = state.pop()?;
                        state.stack.push(boolean(a.eq(0u64)));
                    }
                    _ => state.binary(op)?,
                }
            }
            if pc == f.ops.len() {
                require(
                    state.stack.len() == 1 && state.stack[0].get_size() == 64,
                    "expected one i64 result",
                )?;
                state.out.result = Some(state.pop()?);
            }
            paths.push(state.out);
        }
        Ok(paths)
    }
}
