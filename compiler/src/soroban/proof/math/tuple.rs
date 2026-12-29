//! A tuple probe first checks the outer tag, then asks the host to
//! unpack exactly N words. A wrong tag is recoverable. A wrong vector
//! length aborts the host call, even in TryFromVal's probe.
use super::*;

fn fields<'a>(ty: &'a Ty, defs: &'a Defs) -> Option<Vec<&'a Ty>> {
    match ty {
        Ty::Option(t) | Ty::Result(t, _) => fields(t, defs),
        Ty::Tuple(parts) => Some(parts.iter().collect()),
        Ty::Named(name) => match defs.types.get(name) {
            Some(Data::TupleStruct(parts)) => Some(parts.iter().map(|(_, t)| t).collect()),
            _ => None,
        },
        _ => None,
    }
}

impl Execution<'_> {
    // A different Vec<T> type checks the outer object only. Keep the
    // recorded writes for a later fallible read. Tuple error recovery
    // similarly sees the exact stored words through a Vec<Val> view.
    pub(super) fn vector_projection(
        &mut self,
        word: &Value,
        inner: &Value,
        to: &Ty,
    ) -> Option<Value> {
        let Ty::Vec(t) = to else { return None };
        let term = match (&inner.ty, &*inner.term) {
            (Ty::Vec(_), _) => collections::vector_view(inner, to).term,
            (Ty::Tuple(_), Term::Record(items)) if **t == Ty::Val => Rc::new(Term::Collection(
                "vec_literal".into(),
                items.iter().map(|(_, v)| v.clone()).collect(),
                Int::from(items.len() as u64),
            )),
            _ => return None,
        };
        let mut view = self.input(
            to,
            function(&format!("unbox_{to:?}"), std::slice::from_ref(word)),
        );
        view.term = term;
        view.local_bits = word.local_bits.clone();
        Some(view)
    }

    // Only decide probes for fully known layouts. Tuple conversions read
    // every field, whereas Vec and Map defer those conversions until access.
    // A sparse array uses Void for None and a Bytes object even at width 0.
    pub(super) fn layout_probe(&self, value: &Value, target: &Ty) -> Option<Bool> {
        if &value.ty == target {
            return Some(self.recheck(value).unwrap_or_else(|| boolean(true)));
        }
        if let (Ty::Tuple(_), Term::Record(items), Ty::Tuple(types)) =
            (&value.ty, &*value.term, target)
        {
            if items.len() != types.len() {
                return None;
            }
            let checks = items
                .iter()
                .zip(types)
                .map(|((_, v), t)| self.layout_probe(v, t))
                .collect::<Option<Vec<_>>>()?;
            return Some(all(&checks));
        }
        let (source, present) = match &value.ty {
            Ty::Option(t) => (&**t, value.present()),
            t => (t, boolean(true)),
        };
        let (to, optional) = match target {
            Ty::Option(t) => (&**t, true),
            t => (t, false),
        };
        let fits = if *to == Ty::Bytes {
            source.fixed_bytes()?;
            boolean(true)
        } else if let Some(Ty::BytesN(n)) = to.fixed_bytes() {
            if let Some(from) = source.fixed_bytes() {
                boolean(from == Ty::BytesN(n))
            } else if let Ty::BytesN(width) = source {
                boolean(*width == n)
            } else if value.ty == Ty::Bytes {
                collections::len(value).eq(i64::from(n))
            } else if self.aggregate_tag(source)? != Ty::Bytes.tag()? && *source != Ty::Void {
                boolean(false)
            } else {
                return None;
            }
        } else {
            return None;
        };
        Some(if optional {
            present.implies(fits)
        } else {
            all(&[present, fits])
        })
    }

    // For immediate discriminants, the exact word determines whether
    // execution reaches the next field. In particular, Error on a Result
    // must match the declared category and code rather than its Ok type.
    fn continues(&mut self, word: &Value, bits: &Int, ty: &Ty, live: &Bool) -> Bool {
        match ty {
            Ty::Option(t) => any(&[bits.eq(2), self.continues(word, bits, t, live)]),
            Ty::Result(t, e) => bits.modulo(256).eq(3).ite(
                &self.continues(word, bits, e, live),
                &self.continues(word, bits, t, live),
            ),
            Ty::Bool => bits.le(1),
            Ty::U32 | Ty::I32 => bits.modulo(1i64 << 32).eq(ty.tag().unwrap()),
            Ty::Error => bits.modulo(256).eq(3),
            _ => {
                if let Ty::Named(name) = ty {
                    if let Data::Enum(codes, true) = &self.program.defs.types[name] {
                        return any(&codes
                            .values()
                            .map(|code| bits.eq((u64::from(*code) << 32) | 3))
                            .collect::<Vec<_>>());
                    }
                }
                self.trial = Some(vec![]);
                self.convert(word, ty, live, false);
                all(&self.trial.take().unwrap())
            }
        }
    }

    pub(in super::super) fn guard_unpack(&mut self, word: &Value, ty: &Ty, live: &Bool) {
        let defs = &self.program.defs;
        let Some(parts) = fields(ty, defs) else {
            return;
        };
        let source = match &*word.term {
            // A value constructed as this tuple already has the right
            // arity, including each eager tuple member. Code validation
            // of forwarded errors still runs in convert.
            Term::Wrapped(item) if &item.ty == ty => return,
            Term::Wrapped(item) => Some(item),
            _ => None,
        };
        let tag = soroban_env_common::Tag::VecObject as i64;
        let vector = match source.and_then(|v| self.aggregate_tag(&v.ty)) {
            Some(actual) => boolean(actual == tag),
            None => self.payload(word).modulo(1i64 << 32).eq(tag),
        };
        // Both a tuple literal and an SDK vector constrain this same
        // width when boxed. Do not assume a width on a non-vector.
        let width = function("boxed_vector_width", std::slice::from_ref(word));
        let unpack = all(&[live.clone(), vector]);
        self.guard(&unpack, width.eq(parts.len() as u64));
        let Some(last) = parts.iter().rposition(|t| fields(t, defs).is_some()) else {
            return;
        };

        // Nested unpacks are ordered. An earlier field conversion error
        // returns before any later host request. Vec and Map contents
        // remain lazy. For an unknown container keep completion opaque.
        let mut visit = all(&[unpack, width.eq(parts.len() as u64)]);
        for (i, item) in parts[..=last].iter().enumerate() {
            if visit.simplify().as_bool() == Some(false) {
                return;
            }
            let value = match source.map(|v| (v, &*v.term)) {
                Some((v, _)) if matches!(&v.ty, Ty::Vec(t) if **t==Ty::Val) => {
                    collections::at(v, &Value::atom(Ty::U32, Int::from(i as u64)), &Ty::Val)
                }
                Some((_, Term::Record(values))) => {
                    let Some((_, v)) = values.get(i) else { return };
                    self.convert(v, &Ty::Val, &visit, false)
                }
                _ => {
                    let done = function(
                        &format!("nested_unpack_returns_{ty:?}"),
                        std::slice::from_ref(word),
                    );
                    self.guard(&visit, done.ne(0));
                    return;
                }
            };
            self.guard_unpack(&value, item, &visit);
            if i < last {
                let bits = self.payload(&value);
                visit = all(&[visit.clone(), self.continues(&value, &bits, item, &visit)]);
            }
        }
    }
}
