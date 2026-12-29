//! Mathematical model of the protocol 30 Val wire representation.
use super::*;

impl Value {
    // A relative object handle may change after a host read. This
    // observation is only used for the two immediate sentinels, Void
    // and Error. Both survive a change in object identity.
    pub(super) fn sentinel_word(&self) -> Option<&Int> {
        match self.term.as_ref() {
            Term::Wire(bits) => Some(bits),
            Term::Choice(..) => self.local_bits.as_ref(),
            _ => None,
        }
    }

    pub(super) fn require_live_value(&self) -> Res<()> {
        if self.ty != Ty::Val {
            return Ok(());
        }
        // Branches may share whole subtrees. Check each node once even
        // when a sequence of conditional swaps has exponentially many paths.
        let mut pending = vec![self];
        let mut visited = BTreeSet::new();
        while let Some(value) = pending.pop() {
            match &*value.term {
                Term::Raw(_) => return Err("a Val from raw payload bits can be inspected, but cannot be treated as a live host value in a proof".into()),
                Term::Choice(_, a, b) if visited.insert(Rc::as_ptr(&value.term)) => {
                    pending.extend([a,b]);
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Execution<'_> {
    pub(super) fn payload(&mut self, value: &Value) -> Int {
        // Only the current slot establishes identity. A traversed child
        // can predate a host read that assigned a new relative handle.
        if let Some(bits) = &value.local_bits {
            return bits.clone();
        }
        self.payload_with_budget(value, &mut 256)
    }

    fn payload_with_budget(&mut self, value: &Value, remaining: &mut usize) -> Int {
        match &*value.term {
            Term::Raw(bits) => return bits.clone(),
            Term::Wire(bits) => {
                // Direct copies have local_bits. After a host projection
                // an object keeps its type but may receive a new relative
                // handle. Immediate values retain the complete word.
                let tag = bits.modulo(256);
                let object = all(&[tag.ge(64), tag.lt(80)]);
                let handle = self.fresh(&Ty::U32, "relative_handle").raw;
                return object.ite(&(handle * (1i64 << 32) + tag), bits);
            }
            Term::Choice(test, a, b) if *remaining > 0 => {
                *remaining -= 1;
                return test.ite(
                    &self.payload_with_budget(a, remaining),
                    &self.payload_with_budget(b, remaining),
                );
            }
            Term::Wrapped(v) => match v.ty {
                Ty::Void => return Int::from(2),
                // A conditional conversion to Val can leave an Option in
                // either arm, even after the Rust Result is unwrapped.
                // Only absence serializes to Void. A present byte, text
                // or tuple object keeps its tag, never a predicted handle.
                Ty::Option(ref t)
                    if matches!(
                        **t,
                        Ty::Bytes
                            | Ty::BytesN(_)
                            | Ty::String
                            | Ty::Tuple(_)
                            | Ty::Vec(_)
                            | Ty::Map(..)
                    ) =>
                {
                    let handle = self.fresh(&Ty::U32, "optional_handle").raw;
                    let object = handle * (1i64 << 32) + t.tag().unwrap();
                    return v.present().ite(&object, &Int::from(2));
                }
                Ty::Symbol => {
                    if let Term::Symbol(len) = &*v.term {
                        return self.constructed_symbol_bits(v, len);
                    }
                }
                Ty::Bool | Ty::Error => return v.raw.clone(),
                Ty::U32 | Ty::I32 => {
                    let width = Int::from(1i64 << 32);
                    return v.raw.modulo(&width) * width + v.ty.tag().unwrap();
                }
                _ => {}
            },
            _ => {}
        }
        // A model of content does not determine the transient object
        // handle. Overapproximate when a computation lost its identity.
        self.fresh(&Ty::U64, "unknown_payload").raw
    }

    pub(super) fn wire(&mut self, op: &Wire, args: &[Value]) -> Value {
        if *op == Wire::FromPayload {
            if let Term::Payload(original) = &*args[0].term {
                return original.clone();
            }
            // Do not treat a well-shaped payload as a live host object or
            // infer relationships between it and arbitrary stored values.
            let mut value = self.fresh(&Ty::Val, "raw_val");
            value.term = Rc::new(Term::Raw(args[0].raw.clone()));
            return value;
        }
        let bits = self.payload(&args[0]);
        let tag = bits.modulo(256);
        let object = all(&[tag.ge(64), tag.lt(80)]);
        match op {
            Wire::Payload => Value {
                ty: Ty::U64,
                raw: bits,
                term: Rc::new(Term::Payload(args[0].clone())),
                local_bits: None,
            },
            Wire::ShallowEq => Value::boolean(bits.eq(self.payload(&args[1]))),
            Wire::Object => Value::boolean(object),
            Wire::Tag => {
                let valid = any(&[tag.lt(15), object]);
                Value::atom(Ty::U32, valid.ite(&tag, &Int::from(127)))
            }
            _ => {
                let minor = bits.div(256).modulo(1 << 24);
                let major = bits.div(1i64 << 32);
                let error = any(&[minor.eq(0), all(&[minor.lt(10), major.lt(10)])]);
                let handle = any(&[object, tag.eq(4), tag.eq(5)]);
                Value::boolean(any(&[
                    bits.le(2),
                    all(&[tag.eq(3), error]),
                    all(&[handle, minor.eq(0)]),
                    all(&[tag.ge(6), tag.le(13)]),
                    all(&[tag.eq(14), bits.lt(1i64 << 62)]),
                ]))
            }
        }
    }
}
