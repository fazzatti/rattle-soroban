//! An isolated fallible SDK call often constructs two or three nested
//! Rust results just to test their flags. Keep each flag on the stack and
//! save a payload only if a projection can read it. The word may be a
//! rejected raw Val, so never narrow it or eagerly check its success type.
use super::*;

fn plain(t: &Ty) -> bool {
    match t {
        Ty::Bool
        | Ty::Void
        | Ty::U32
        | Ty::I32
        | Ty::U64
        | Ty::I64
        | Ty::I128
        | Ty::U128
        | Ty::Val
        | Ty::Error
        | Ty::Symbol
        | Ty::Address
        // The ABI accepts either address tag and leaves the original
        // object word intact. Only the private Result pair is packed.
        | Ty::MuxedAddress
        | Ty::Bytes
        | Ty::String
        | Ty::ConversionError(_)
        | Ty::InvokeError => true,
        Ty::Option(t) | Ty::Vec(t) => plain(t),
        Ty::Map(k, v) | Ty::Result(k, v) => plain(k) && plain(v),
        Ty::Tuple(ts) => ts.iter().all(plain),
        _ => false,
    }
}

fn allowed(t: &Ty) -> bool {
    match t {
        Ty::LocalResult(ok, err) => ok != err && allowed(ok) && allowed(err),
        t => plain(t),
    }
}

#[derive(Default)]
struct Results {
    calls: BTreeSet<Call>,
    read: BTreeSet<Ty>,
}

impl Results {
    fn call(&mut self, c: &Call, made: &mut BTreeSet<Ty>) -> Option<()> {
        if c.args.iter().chain([&c.ret]).all(plain) {
            return Some(());
        }
        match (&c.op, c.args.as_slice(), &c.ret) {
            (Op::Pack(keys), [Ty::Bool, payload], ty @ Ty::LocalResult(a, b))
                if keys.is_empty()
                    && allowed(ty)
                    && (payload == &**a
                        || payload == &**b
                        || (payload == &Ty::Val
                            && plain(a)
                            && matches!(**b, Ty::ConversionError(_))))
                    && made.insert(ty.clone()) => {}
            (Op::Field(key), [ty @ Ty::LocalResult(a, b)], result) if made.contains(ty) => {
                match key.as_str() {
                    "0" if result == &Ty::Bool => {}
                    "1" if result == &**a || result == &**b => {
                        self.read.insert(ty.clone());
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
        self.calls.insert(c.clone());
        Some(())
    }

    // At most one live constructor of each type per invocation. Opposite
    // arms can use the same slot. Sequential calls, back edges and calls
    // into another Rust method cannot overwrite a live payload.
    fn scan(&mut self, code: &Code, made: &mut BTreeSet<Ty>) -> Option<()> {
        for step in code {
            match step {
                Step::Call(c) => self.call(c, made)?,
                Step::Block(b) => self.scan(b, made)?,
                Step::If(a, b) => {
                    let mut other = made.clone();
                    self.scan(a, made)?;
                    self.scan(b, &mut other)?;
                    made.extend(other);
                }
                Step::Invoke(_) | Step::Bounded(..) | Step::While(..) => return None,
                _ => {}
            }
        }
        Some(())
    }
}

impl Layout {
    pub(in crate::soroban::backend) fn register_results(
        &mut self,
        p: &Program,
        spaces: &mut [Space],
    ) {
        for (m, s) in p.methods.iter().zip(spaces) {
            let sig = &p.defs.functions[&m.name];
            if !sig.public
                || !plain(&sig.ret)
                || !sig.args.iter().all(|(_, t)| plain(t))
                || !m.locals.iter().all(allowed)
                || s.observes_handles
                || s.enabled
                || s.in_globals
                || !s.records.is_empty()
                || !s.prepared.is_empty()
                || !s.packed.is_empty()
            {
                continue;
            }
            let mut candidate = Results::default();
            let mut made = BTreeSet::new();
            if candidate.scan(&m.code, &mut made).is_none() || made.is_empty() {
                continue;
            }
            let need = candidate
                .read
                .iter()
                .filter(|ty| !matches!(self.result_slots.get(*ty), Some(Some(_))))
                .count();
            if self.globals.len() + need > 16 {
                continue;
            }
            for ty in made {
                let save = candidate.read.contains(&ty);
                let slot = self.result_slots.entry(ty).or_default();
                if save && slot.is_none() {
                    *slot = Some(self.globals.len() as u32);
                    self.globals.push(0);
                }
            }
            s.packed.extend(candidate.calls);
        }
    }
}

impl Body<'_> {
    pub(super) fn registered_result(&mut self, c: &Call) -> bool {
        match &c.op {
            Op::Pack(_) => {
                let Some(&slot) = self.layout.result_slots.get(&c.ret) else {
                    return false;
                };
                if let Some(id) = slot {
                    self.ops(&[G(1), I::GlobalSet(id)]);
                }
                self.ops(&[G(0)]);
            }
            Op::Field(key) => {
                let Some(&slot) = self.layout.result_slots.get(&c.args[0]) else {
                    return false;
                };
                if key == "0" {
                    self.ops(&[G(0)]);
                } else {
                    self.ops(&[I::GlobalGet(slot.unwrap())]);
                }
                // A nested result's physical representation is its own
                // checked flag. Every other projection retains its SDK tag
                // validation, including ordinary Option and Error values.
                if matches!(c.ret, Ty::LocalResult(..)) {
                    self.checked(&Ty::Bool);
                } else {
                    self.checked(&c.ret);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/results.rs"]
mod tests;
