//! A Result<Val, ContractError> can carry an undeclared Error through
//! Ok(Val). IntoVal forwards it. Only TryFromVal checks the enum.
use super::*;

#[cfg(test)]
#[path = "../../../../tests/internal/reply.rs"]
mod tests;

enum Accepted<'a> {
    AnyError,
    Declared(&'a BTreeMap<String, u32>),
}

fn boxed_reply(value: &Value) -> Int {
    function(
        &format!("box_Val_{:?}", value.ty),
        std::slice::from_ref(value),
    )
}

impl<'a> Execution<'a> {
    fn reply_error<'t>(&self, ty: &'t Ty) -> Option<(&'t Ty, Accepted<'a>)> {
        let err = match ty {
            Ty::Result(_, e) if self.program.defs.forwards_val(ty) => e.as_ref(),
            _ => return None,
        };
        self.accepted_error(err)
    }

    fn accepted_error<'t>(&self, err: &'t Ty) -> Option<(&'t Ty, Accepted<'a>)> {
        if let Ty::Named(name) = err {
            if let Some(Data::Enum(codes, true)) = self.program.defs.types.get(name) {
                return Some((err, Accepted::Declared(codes)));
            }
        }
        (*err == Ty::Error).then_some((err, Accepted::AnyError))
    }

    pub(in super::super) fn sparse_result(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Result(t, e)
            if matches!(**t, Ty::Option(_)) && self.program.defs.forwards_val(t)
                && e.contract_error(&self.program.defs))
    }

    // Sending an undeclared error is legal. Only an actual typed decode
    // can reject it. A symbolic Err(E) projection exists precisely when
    // that error channel accepts the entire word, including the category.
    fn project_reply_error(
        &mut self,
        reply: &Value,
        bits: &Int,
        (err, accepted): (&Ty, Accepted<'a>),
        active: &Bool,
        wrap: bool,
    ) {
        let error = bits.modulo(256).eq(3);
        let (known, payload) = match accepted {
            Accepted::AnyError => (error.clone(), bits.clone()),
            Accepted::Declared(codes) => {
                let known = any(&codes
                    .values()
                    .map(|code| bits.eq((u64::from(*code) << 32) | 3))
                    .collect::<Vec<_>>());
                if !wrap {
                    self.guard(active, error.implies(&known));
                }
                (known, bits.div(1i64 << 32))
            }
        };
        if self.trial.is_none() {
            if let Some(valid) = self.recheck(reply) {
                self.domain
                    .push(active.implies(valid.eq(error.implies(&known))));
            }
            let number = function(&format!("unbox_{err:?}"), std::slice::from_ref(reply));
            self.domain
                .push(all(&[active.clone(), known]).implies(number.eq(payload)));
        }
    }

    // A contract return forwards one Val through its declared sparse
    // type. Use that word for both discriminants. Sending a value never
    // validates the receiving contract's error enum.
    pub(in super::super) fn sparse_output(
        &mut self,
        word: &Value,
        to: &Ty,
        active: &Bool,
    ) -> Option<Value> {
        let (inner, channel) = match (&word.ty, to) {
            (Ty::Val, Ty::Option(t)) if self.reply_error(t).is_some() => (t, None),
            (Ty::Val, Ty::Result(t, e)) if self.sparse_result(to) => (t, self.accepted_error(e)),
            _ => return None,
        };
        let bits = self.payload(word);
        let present = if matches!(to, Ty::Option(_)) {
            bits.ne(2)
        } else {
            bits.modulo(256).ne(3)
        };
        let active_item = all(&[active.clone(), present.clone()]);
        let item = self.convert(word, inner, &active_item, true);
        let raw = function(&format!("forward_{to:?}"), std::slice::from_ref(word));
        let mut out = Value::atom(to.clone(), raw);
        self.domain.push(active.implies(out.present().eq(&present)));
        self.domain
            .push(active.implies(boxed_reply(&out).eq(&word.raw)));
        let unboxed = function(&format!("unbox_{inner:?}"), std::slice::from_ref(&out));
        self.domain.push(active_item.implies(unboxed.eq(&item.raw)));
        if let Some(channel) = channel {
            self.project_reply_error(&out, &bits, channel, active, true);
            out.local_bits = Some(bits);
        } else if let (Some(valid), Some(known)) = (self.recheck(&out), self.recheck(&item)) {
            self.domain.push(active_item.implies(valid.eq(known)));
        }
        out.term = Rc::new(Term::Stored(present, item));
        Some(out)
    }

    pub(super) fn reply_conversion(
        &mut self,
        v: &Value,
        to: &Ty,
        active: &Bool,
        wrap: bool,
    ) -> Option<Value> {
        if *to == Ty::Val && self.reply_error(&v.ty).is_some() {
            // Deliberately omit the ordinary inverse and infallibility
            // axioms: decoding this very word may still reject the code.
            let raw = boxed_reply(v);
            let mut encoded = Value::atom(Ty::Val, raw);
            // Recover the underlying word. A nested Option must still
            // distinguish Void from other tags. Term::Wire retains the
            // immediate and permits a fresh handle after a host read.
            let bits = self.payload(v);
            encoded.term = Rc::new(Term::Wire(bits.clone()));
            encoded.local_bits = Some(bits);
            return Some(encoded);
        }
        if v.ty != Ty::Val {
            return None;
        }
        if let (Ty::Error, Some(bits)) = (to, v.sentinel_word()) {
            // The failure arm of TryFromVal must return the rejected word,
            // including its category. This is independent of enum validity.
            self.guard(active, bits.modulo(256).eq(3));
            return Some(Value::atom(Ty::Error, bits.clone()));
        }
        let channel = self.reply_error(to)?;
        let bits = self.payload(v);
        let error = bits.modulo(256).eq(3);
        let raw = function(&format!("forward_{to:?}"), std::slice::from_ref(v));
        let mut reply = Value::atom(to.clone(), raw);
        self.project_reply_error(&reply, &bits, channel, active, wrap);
        if self.trial.is_none() {
            // IntoVal(Ok(word)) preserves the same semantic ledger key,
            // even for a word that a later typed conversion will reject.
            self.domain
                .push(active.implies(boxed_reply(&reply).eq(&v.raw)));
            // A probe asks only about validity. A dead branch or a
            // rejected error must never acquire an enum membership fact.
            self.domain
                .push(active.implies(reply.present().eq(error.not())));
            let item = function("unbox_Val", std::slice::from_ref(&reply));
            self.domain
                .push(all(&[active.clone(), error.not()]).implies(item.eq(&v.raw)));
        }
        reply.term = Rc::new(Term::Stored(error.not(), v.clone()));
        reply.local_bits = Some(bits);
        Some(reply)
    }
}
