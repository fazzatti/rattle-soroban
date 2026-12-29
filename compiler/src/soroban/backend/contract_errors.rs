//! A typed contract error can leave an SDK invocation in its ordinary
//! result register. Host 30.0.1 (host/frame.rs, with_frame) escalates
//! Ok(Error(Contract, code)) to Err before persisting instance storage,
//! rolling back the frame. try_call recovers that same error word.
//! The equivalence concerns contract results and effects. Diagnostics,
//! metering and the raw Wasm failure signal can differ.
use super::*;
use wasmparser::{Operator as W, OperatorsReader};

#[derive(Default)]
pub(super) struct Plan {
    guards: Vec<Call>,
    returns: BTreeSet<String>,
}

// A success cannot have all low 32 bits equal to 3. In particular a
// struct is an SDK map or a private, eight-byte-aligned record address.
// A wire Option of a scalar is either Void or the value itself. Keep
// arbitrary words, Error, Result, local carriers and unknown layouts out.
fn distinct(t: &Ty, defs: &Defs) -> bool {
    match t {
        Ty::Void
        | Ty::Bool
        | Ty::U32
        | Ty::I32
        | Ty::U64
        | Ty::I64
        | Ty::U128
        | Ty::I128
        | Ty::I256
        | Ty::U256
        | Ty::Symbol
        | Ty::String
        | Ty::Address => true,
        Ty::Option(t) => matches!(t.as_ref(), Ty::Address | Ty::U32 | Ty::Symbol | Ty::U64),
        Ty::Named(name) => {
            matches!(defs.types.get(name), Some(Data::Struct(_)))
                && !defs.tagged_records.contains(name)
        }
        _ => false,
    }
}

fn literal(defs: &Defs, c: &Call, before: &[Step], next: Option<&Step>) -> bool {
    let Op::Guard(Some(n), Some(name)) = &c.op else {
        return false;
    };
    if c.args != [Ty::Bool]
        || !matches!(defs.types.get(name), Some(Data::Enum(codes, true))
            if codes.values().any(|v| v == n))
    {
        return false;
    }
    // A discarded assertion has no payload. A panic in a fallback can
    // carry the surrounding expression type, but only after literal false.
    (c.ret == Ty::Void && matches!(next, Some(Step::Drop)))
        || (!matches!(c.ret, Ty::Option(_))
            && distinct(&c.ret, defs)
            && matches!(before, [.., Step::Call(Call {op: Op::Literal(v),args,ret:Ty::Bool})]
                if v == "0" && args.is_empty()))
}

// A direct Self::method call to an export enters the same Wasm body as
// the host. Keep every public argument check. Unit methods must still
// produce Void (2). For other returns, distinct() establishes that the
// ordinary typed success cannot collide with an error (low word 3).
fn checked_export(sig: &Signature, code: &[Step]) -> bool {
    (sig.ret != Ty::Void || code.ends_with(&Expr::void().code))
        && sig.args.iter().enumerate().all(|(i, (_, ty))| {
            matches!(code.get(3 * i..3 * i + 3),
                Some([Step::Get(a), Step::Call(c), Step::Set(b)])
                    if a == b && *a as usize == i && c.op == Op::Check
                        && c.args == std::slice::from_ref(ty) && &c.ret == ty)
        })
}

impl Plan {
    // All sites must qualify. If one still needs fail_with_error the
    // extra tests at internal call sites would not save the import.
    pub(super) fn new(p: &Program, spaces: &[linear::Space]) -> Option<Self> {
        if p.defs.contracts.is_empty()
            || spaces.iter().any(|s| s.observes_handles)
            || !p.defs.no_user_conversions()
        {
            return None;
        }
        let mut plan = Self::default();
        let mut callers = BTreeMap::new();
        for method in &p.methods {
            plan.scan(&p.defs, &method.name, &method.code, &mut callers)?;
        }
        // Every incoming edge, including private-to-private calls and
        // calls inside branches or loops, must propagate the first failure.
        let mut pending: Vec<_> = plan.returns.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            let sig = p.defs.functions.get(&name)?;
            // A public tuple leaving the VM is a host vector. A private
            // pair can use packed bits, so do not propagate through it.
            let wire_tuple = sig.public
                && matches!(sig.ret, Ty::Tuple(_))
                && !callers.contains_key(name.as_str());
            if !(wire_tuple || distinct(&sig.ret, &p.defs)) || name == "__check_auth" {
                return None;
            }
            if let Some(parents) = callers.get(name.as_str()) {
                if sig.public
                    && !p
                        .methods
                        .iter()
                        .any(|m| m.name == name && checked_export(sig, &m.code))
                {
                    return None;
                }
                for &caller in parents {
                    if plan.returns.insert(caller.to_owned()) {
                        pending.push(caller.to_owned());
                    }
                }
            }
        }
        Some(plan)
    }

    fn scan<'a>(
        &mut self,
        defs: &Defs,
        owner: &'a str,
        code: &'a [Step],
        callers: &mut BTreeMap<&'a str, Vec<&'a str>>,
    ) -> Option<()> {
        for (i, step) in code.iter().enumerate() {
            match step {
                Step::Call(c) if matches!(c.op, Op::Guard(..)) => {
                    if !literal(defs, c, &code[..i], code.get(i + 1)) {
                        return None;
                    }
                    if !self.guards.contains(c) {
                        self.guards.push(c.clone());
                    }
                    self.returns.insert(owner.to_owned());
                }
                Step::Call(Call {
                    op: Op::Host(n) | Op::ExplicitHost(n),
                    ..
                }) if matches!(n.as_str(), "fail_with_error" | "call" | "try_call") => return None,
                // Named, infallible SDK clients still use the very same
                // host call and validate its reply before returning. A
                // failed host call traps before our guard can execute.
                Step::Call(Call {
                    op:
                        Op::External(Invocation {
                            method: Some(_),
                            fallible: false,
                            output,
                        }),
                    args,
                    ret,
                }) if args.first() == Some(&Ty::Address)
                    && ret == output
                    && distinct(ret, defs) => {}
                Step::Call(Call {
                    op: Op::External(_),
                    ..
                }) => return None,
                Step::Invoke(name) => callers.entry(name).or_default().push(owner),
                Step::Block(inner) => self.scan(defs, owner, inner, callers)?,
                Step::Bounded(a, b, _) | Step::If(a, b) | Step::While(a, b) => {
                    self.scan(defs, owner, a, callers)?;
                    self.scan(defs, owner, b, callers)?;
                }
                _ => {}
            }
        }
        Some(())
    }

    pub(super) fn guard(&self, c: &Call) -> Option<(usize, u32)> {
        let Op::Guard(Some(n), _) = c.op else {
            return None;
        };
        self.guards.iter().position(|g| g == c).map(|id| (id, n))
    }

    pub(super) fn propagate(
        &self,
        name: &str,
        body: &mut locals::Emitter,
        labels: &mut Labels,
        depth: u32,
    ) {
        if !self.returns.contains(name) {
            return;
        }
        // Duplicate the return word in the scratch suffix. br_if to the
        // function label consumes only the condition on success, leaving
        // the identical word on the stack for the original consumer.
        let slot = labels.scratch;
        labels.sites.push(Site {
            at: body.position(),
            action: Action::Propagate { slot, depth },
        });
        body.instruction(&I::LocalTee(slot))
            .instruction(&I::LocalGet(slot))
            .instruction(&I::I32WrapI64)
            .instruction(&I::I32Const(3))
            .instruction(&I::I32Eq)
            .instruction(&I::BrIf(depth));
    }

    pub(super) fn lift_guard(
        &self,
        input: &mut OperatorsReader,
        code: &mut Code,
        id: usize,
        discard: bool,
    ) -> Res<()> {
        let Some(
            call @ Call {
                op: Op::Guard(Some(n), _),
                ..
            },
        ) = self.guards.get(id)
        else {
            return Err("unknown literal contract guard".into());
        };
        if !matches!(input.read(), Ok(W::I64Eqz))
            || !matches!(
                input.read(),
                Ok(W::If {
                    blockty: wasmparser::BlockType::Empty
                })
            )
            || !matches!(input.read(), Ok(W::I64Const{value}) if value == error(*n))
            || !matches!(input.read(), Ok(W::Return))
            || !matches!(input.read(), Ok(W::End))
            || (!discard && !matches!(input.read(), Ok(W::I64Const { value: 2 })))
        {
            return Err("incorrect contract error return".into());
        }
        code.push(Step::Call(call.clone()));
        if discard {
            code.push(Step::Drop);
        }
        Ok(())
    }

    pub(super) fn lift_propagation(
        &self,
        input: &mut OperatorsReader,
        code: &[Step],
        slot: u32,
        depth: u32,
    ) -> Res<()> {
        if !matches!(code.last(),Some(Step::Invoke(name)) if self.returns.contains(name))
            || !matches!(input.read(),Ok(W::LocalTee{local_index}) if local_index==slot)
            || !matches!(input.read(),Ok(W::LocalGet{local_index}) if local_index==slot)
            || !matches!(input.read(), Ok(W::I32WrapI64))
            || !matches!(input.read(), Ok(W::I32Const { value: 3 }))
            || !matches!(input.read(), Ok(W::I32Eq))
            || !matches!(input.read(),Ok(W::BrIf{relative_depth}) if relative_depth==depth)
        {
            return Err("incorrect internal contract error propagation".into());
        }
        Ok(())
    }
}

// Error tag 3, ScErrorType::Contract 0, exact unsigned code in high bits.
fn error(n: u32) -> i64 {
    (i64::from(n) << 32) | 3
}

pub(super) fn reject(
    body: &mut locals::Emitter,
    labels: &mut Labels,
    id: usize,
    n: u32,
    discard: bool,
) {
    labels.sites.push(Site {
        at: body.position(),
        action: Action::Reject { id, discard },
    });
    body.instruction(&I::I64Eqz)
        .instruction(&I::If(Block::Empty))
        .instruction(&I::I64Const(error(n)))
        .instruction(&I::Return)
        .instruction(&I::End);
    if !discard {
        body.instruction(&I::I64Const(2));
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/contract_errors.rs"]
mod tests;
