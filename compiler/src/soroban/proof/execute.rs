//! Symbolic execution with guarded side effects. Each storage access uses
//! the actual key. Writes override earlier state only when their keys alias.
use super::*;

pub(super) mod debug;
#[cfg(test)]
#[path = "../../../tests/internal/stored_words.rs"]
mod stored_words;

// Looking up an unknown variant or unpacking a struct with non-symbol
// keys can abort in the host, even during try_get. Vec and Map are lazy.
fn resolves_symbol(ty: &Ty, defs: &Defs, seen: &mut BTreeSet<String>) -> bool {
    match ty {
        Ty::Named(name) if seen.insert(name.clone()) => match &defs.types[name] {
            Data::Union(_) | Data::Struct(_) => true,
            Data::TupleStruct(fields) => fields.iter().any(|(_, t)| resolves_symbol(t, defs, seen)),
            Data::Enum(..) => false,
        },
        Ty::Tuple(items) => items.iter().any(|t| resolves_symbol(t, defs, seen)),
        Ty::Option(t) | Ty::Result(t, _) => resolves_symbol(t, defs, seen),
        _ => false,
    }
}

pub(super) fn same_key(a: &[Value], b: &[Value]) -> Bool {
    all(&a.iter().zip(b).map(|(x, y)| x.eq(y)).collect::<Vec<_>>())
}

impl Value {
    // A checked storage lookup retains a distinct presence guard.
    // Changing the view of a fixed byte payload must not invent a new
    // unbox function, erase the last write, or assert the key exists.
    fn stored_byte_view(&self, target: &Ty) -> Option<Self> {
        let (Ty::Option(from), Ty::Option(to)) = (&self.ty, target) else {
            return None;
        };
        if from.fixed_bytes().as_ref() != Some(to.as_ref())
            && to.fixed_bytes().as_ref() != Some(from.as_ref())
        {
            return None;
        }
        let view = |value: &Self| Self {
            ty: *to.clone(),
            ..value.clone()
        };
        // A local Some([u8; N]) can also be the inner value of an
        // already-present entry. Keep this distinct from the outer hit.
        let term = match &*self.term {
            Term::Stored(present, v) if v.ty == **from => Term::Stored(present.clone(), view(v)),
            Term::Wrapped(v) if v.ty == **from => Term::Wrapped(view(v)),
            _ => return None,
        };
        Some(Self {
            ty: target.clone(),
            term: Rc::new(term),
            ..self.clone()
        })
    }

    // Only look through an Option if both operands are definitely Some.
    // Preserve the ordinary equality for an absent or conditional entry.
    fn known_payload(&self) -> Option<&Value> {
        match &*self.term {
            Term::Wrapped(v) if matches!(self.ty, Ty::Option(_)) => Some(v),
            Term::Stored(present, value) if present.simplify().as_bool() == Some(true) => {
                Some(value)
            }
            _ => None,
        }
    }

    // Both guards and postconditions can assert a conjunction. Only split
    // those nodes. Taking a disjunct by itself would change the claim.
    pub(super) fn equalities(&self) -> Vec<(Value, Value)> {
        let mut equations = Vec::new();
        let mut pending = vec![self];
        let mut seen = BTreeSet::new();
        while let Some(v) = pending.pop() {
            if !seen.insert(Rc::as_ptr(&v.term)) {
                continue;
            }
            match &*v.term {
                Term::Binary(op, a, b) if op == "&&" => pending.extend([b, a]),
                Term::Binary(op, a, b) if op == "==" => {
                    let (a, b) = a.known_payload().zip(b.known_payload()).unwrap_or((a, b));
                    equations.push((a.clone(), b.clone()))
                }
                _ => {}
            }
        }
        equations
    }
}

impl Execution<'_> {
    fn lookup_pair(&mut self, c: &Call, present: &Bool, payload: Value) -> Value {
        let some = self.construct(c, &[], None, &[Value::constant(Ty::Bool, "1"), payload]);
        let none = self.construct(
            c,
            &[],
            None,
            &[Value::constant(Ty::Bool, "0"), Value::void()],
        );
        Value::choose(present, &some, &none)
    }

    // Select the last live write before checking its tag. A write
    // shadowed by a later set or remove must never trigger a trap.
    // Bound exploration of shared subtrees. Beyond the budget retain
    // the general, checked conversion of an unknown ledger word.
    fn stored_word(&mut self, v: &Value, ty: &Ty, live: &Bool, budget: &mut usize) -> Value {
        if let Term::Choice(cond, yes, no) = &*v.term {
            if *budget != 0 {
                *budget -= 1;
                let a = self.stored_word(yes, ty, &all(&[live.clone(), cond.clone()]), budget);
                let b = self.stored_word(no, ty, &all(&[live.clone(), cond.not()]), budget);
                return Value::choose(cond, &a, &b);
            }
        }
        self.convert(v, ty, live, false)
    }

    fn storage(&mut self, c: &Call, key: &str, id: &str, args: &[Value], live: &Bool) -> Value {
        let slot = &self.program.defs.storage[key];
        let count = slot.keys.len();
        let keys = &args[..count];
        if id == "set" && slot.value == Ty::Val && args[count].ty != Ty::Val {
            // Serialize only for the ledger model. Wasm already carries
            // the SDK word. Its type and tag must survive alias selection.
            let mut write = keys.to_vec();
            write.push(self.convert(&args[count], &Ty::Val, live, false));
            self.track(live, &c.op, &write);
            return Value::void();
        }
        if self.phase == Phase::Body
            && self.linked.is_none()
            && c.op.renewal()
            && self.method.rules.iter().any(|r| {
                matches!(r.kind.as_str(), "renews" | "rejects")
                    || (r.kind == "cover" && !r.effects.is_empty())
            })
        {
            self.validate_renewal(key, id, args, live);
        }
        self.track(live, &c.op, args);
        if !matches!(id, "read" | "get" | "get_or" | "has" | "lookup") {
            return Value::void();
        }
        if !matches!(self.phase, Phase::Body | Phase::Case) {
            self.spec_reads.push(Effect {
                prefix: 0,
                active: live.clone(),
                op: c.op.clone(),
                args: args.to_vec(),
            });
        }
        let state = if self.independent_post && self.phase == Phase::After {
            "post_"
        } else {
            ""
        };
        let (mut present, mut value) = if let Some(world) = &self.linked {
            world.read(key, keys)
        } else {
            (
                self.input(&Ty::Bool, function(&format!("{state}has_{key}"), keys)),
                self.input(
                    &slot.value,
                    function(&format!("{state}initial_{key}"), keys),
                ),
            )
        };
        if self.linked.is_none() && matches!(self.phase, Phase::Body | Phase::After) {
            for write in &self.effects {
                let Op::Storage(k, op) = &write.op else {
                    continue;
                };
                if k != key || !matches!(&**op, "set" | "remove") {
                    continue;
                }
                let alias = same_key(keys, &write.args[..count]);
                let reverse = same_key(&write.args[..count], keys);
                let same = if let Some(same) = self
                    .key_case
                    .as_ref()
                    .and_then(|case| case.matches(keys, &write.args[..count]))
                {
                    all(&[write.active.clone(), boolean(same)])
                } else if self.guards.iter().any(|g| {
                    g.simplify() == alias.not().simplify()
                        || g.simplify() == reverse.not().simplify()
                }) {
                    boolean(false)
                } else {
                    all(&[write.active.clone(), alias])
                };
                let set = op == "set";
                present = Value::choose(
                    &same,
                    &Value::constant(Ty::Bool, if set { "1" } else { "0" }),
                    &present,
                );
                if set {
                    value = Value::choose(&same, &write.args[count], &value);
                }
            }
        }
        // Keep the same scalar input in source theorems for an SDK
        // get().unwrap(), a storage clause's old(key).unwrap(), and
        // get().unwrap_or(0). Required lookups retain a presence guard.
        let item = slot.read_type(id, &c.ret);
        if item != &slot.value {
            // An absent key takes the fallback, even when the default
            // symbolic payload would fail the requested conversion.
            let active = all(&[live.clone(), present.test()]);
            value = self.stored_word(&value, item, &active, &mut 128);
        }
        let scalar = item.integer().is_some() || *item == Ty::Bool;
        let initial =
            || Value::choose(&present.test(), &value, &Value::constant(item.clone(), "0"));
        match id {
            "has" => present,
            "lookup" if matches!(c.ret, Ty::LocalOption(_)) => {
                self.lookup_pair(c, &present.test(), value)
            }
            "lookup" => {
                let some =
                    self.convert(&value, &c.ret, &all(&[live.clone(), present.test()]), true);
                let mut entry =
                    Value::choose(&present.test(), &some, &Value::constant(c.ret.clone(), "0"));
                let payload = if scalar { initial() } else { value };
                entry.term = Rc::new(Term::Stored(present.test(), payload));
                entry
            }
            "get_or" => Value::choose(&present.test(), &value, &args[count]),
            "get" | "read" if scalar => {
                if id == "get" {
                    self.guard(live, present.test());
                }
                initial()
            }
            _ => {
                self.guard(live, present.test());
                value
            }
        }
    }

    fn host(&mut self, id: &str, c: &Call, args: &[Value], live: &Bool) -> Res<Value> {
        // The response is opaque and exists only if the SDK operation
        // completed. This includes the seed and final live iteration.
        if self.phase == Phase::Body
            && ((self.fold.is_some() && iteration::fold::opaque(c))
                || (self.zip.is_some() && iteration::zip::opaque(c)))
        {
            let completed = self.fresh(&Ty::Bool, "sdk_completed");
            self.guard(live, completed.test());
        }
        if id.contains("linear_memory")
            || matches!(
                id,
                "put_contract_data"
                    | "get_contract_data"
                    | "has_contract_data"
                    | "del_contract_data"
                    | "extend_contract_data_ttl"
                    | "extend_contract_data_ttl_v2"
                    | "call"
                    | "try_call"
                    | "contract_event"
            )
        {
            return Err(format!("{}: use a typed storage, auth, event or client declaration for {id}, or build unverified",self.method.name));
        }
        // Inside the two-cursor induction proof, retain the *executed*
        // removal as well as its semantic result. Equality of records
        // alone would not identify the position among duplicate offers.
        if id == "vec_del"
            && self.item.is_none()
            && matches!(
                self.method.iteration.as_ref().map(|i| &i.kind),
                Some(Traversal::Pairs { .. })
            )
        {
            self.track(live, &c.op, args);
        }
        if id == "fail_with_error" {
            self.record_failure(live.clone(), args[0].raw.clone());
            self.guard(live, boolean(false));
        } else if id.starts_with("verify_sig_")
            || matches!(
                id,
                "require_auth"
                    | "require_auth_for_args"
                    | "authorize_as_curr_contract"
                    | "delegate_account_auth"
            )
            || (host::get(id)?.1 == "l" && id != "create_executable_tag")
        {
            self.track(live, &c.op, args);
        }
        if id == "deserialize_from_bytes" && c.ret == Ty::Val {
            if let Some(word) = xdr::decoded(&args[0]) {
                return Ok(word);
            }
        }
        if matches!(id, "u256_val_from_be_bytes" | "i256_val_from_be_bytes") {
            return Ok(self.read_word(&args[0], &c.ret, live));
        }
        if host::observer(id)
            || id.starts_with("map_")
            || id.starts_with("vec_")
            || id.starts_with("bytes_")
        {
            // A fixed Rust word-array read retains its exact type for
            // lowering. Observe its previous vector view, including the
            // ordinary conversion guards on unknown element words.
            if let ("vec_get", [Ty::Array(t, _), _]) = (id, c.args.as_slice()) {
                let mut view = args[0].clone();
                view.ty = Ty::Vec(t.clone());
                return Ok(self.collection(id, &[view, args[1].clone()], &c.ret, live));
            }
            return Ok(self.collection(id, args, &c.ret, live));
        }
        let output = match id {
            "get_current_contract_address" if self.linked.is_some() => {
                self.linked.as_ref().unwrap().address()
            }
            "get_ledger_sequence"
            | "get_ledger_timestamp"
            | "get_ledger_version"
            | "get_current_contract_address"
            | "get_ledger_network_id"
            | "get_max_live_until_ledger" => {
                self.environment.insert(id.to_owned());
                if id == "get_max_live_until_ledger" {
                    let now = self
                        .input(&Ty::U32, Int::new_const("get_ledger_sequence"))
                        .raw;
                    self.domain.push(Int::new_const(id).ge(now));
                }
                self.input(&c.ret, Int::new_const(id))
            }
            "prng_u64_in_inclusive_range" => {
                let lo = &args[0].raw;
                let hi = &args[1].raw;
                self.guard(live, lo.le(hi));
                let sample = self.fresh(&c.ret, id);
                self.domain.push(
                    all(&[live.clone(), lo.le(hi)])
                        .implies(all(&[sample.raw.ge(lo), sample.raw.le(hi)])),
                );
                sample
            }
            "prng_bytes_new" | "prng_vec_shuffle" => {
                let size = if id == "prng_bytes_new" {
                    args[0].raw.clone()
                } else {
                    collections::len(&args[0])
                };
                let mut result = self.fresh(&c.ret, id);
                let observed = collections::len(&result);
                let correct = observed.eq(size);
                if matches!(c.ret, Ty::BytesN(_)) {
                    self.guard(live, correct);
                } else {
                    self.domain.push(live.implies(correct));
                    if id == "prng_bytes_new" {
                        // Preserve the requested size for the source arithmetic
                        // tree. The object and its observed length remain fresh
                        // in SMT, constrained only by the live call above.
                        result.term = Rc::new(Term::Collection(id.into(), args.to_vec(), observed));
                    }
                }
                result
            }
            _ if c.ret == Ty::Void => Value::void(),
            _ => self.fresh(&c.ret, id),
        };
        Ok(output)
    }

    fn construct(
        &mut self,
        c: &Call,
        fields: &[String],
        variant: Option<&str>,
        args: &[Value],
    ) -> Value {
        let mut children = vec![];
        if let Some(name) = variant {
            children.push(("0".to_string(), self.data(&Ty::Symbol, name.as_bytes())));
        }
        for (i, v) in args.iter().enumerate() {
            let id = fields
                .get(i)
                .cloned()
                .unwrap_or_else(|| (i + usize::from(variant.is_some())).to_string());
            children.push((id, v.clone()));
        }
        if !fields.is_empty() {
            children.sort_by(|a, b| a.0.cmp(&b.0))
        }
        let values = children.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>();
        let raw = function(
            &format!("new_{:?}_{}", c.ret, variant.unwrap_or("")),
            &values,
        );
        let mut value = Value::atom(c.ret.clone(), raw);
        for (id, v) in &children {
            self.domain.push(field(&value, id).eq(&v.raw));
        }
        value.term = Rc::new(Term::Record(children));
        value
    }

    pub(super) fn data(&mut self, ty: &Ty, bytes: &[u8]) -> Value {
        if *ty == Ty::Symbol {
            if let Some(symbol) = self.known_symbol(bytes) {
                return symbol;
            }
            // Invalid literals on trapping branches must never alias
            // valid symbols or introduce impossible length assumptions.
            return Value::atom(Ty::Symbol, Int::from(-1));
        }
        let next = self.constants.len() as i64 + 1;
        let key = *self.constants.entry(bytes.to_vec()).or_insert(next);
        let mut v = Value::atom(ty.clone(), Int::from(key));
        if matches!(ty, Ty::BytesN(_) | Ty::Bytes | Ty::String) {
            v.term = Rc::new(Term::Bytes(bytes.to_vec()));
        }
        self.literal_size(&v, bytes.len());
        v
    }

    fn select_field(&mut self, parent: &Value, id: &str, ty: &Ty, live: &Bool) -> Value {
        // The SDK conversion flag is always checked separately. Recover
        // the successful payload only for the exact requested local type.
        let checked = match (&parent.ty, &*parent.term, id) {
            (Ty::LocalResult(ok, err), Term::Record(fields), "1")
                if matches!(
                    **err,
                    Ty::OpaqueError | Ty::ConversionError(types::ConversionKind::Sdk)
                ) && &**ok == ty =>
            {
                fields.get(1)
            }
            _ => None,
        };
        if let Some((_, child)) = checked {
            if let Some(values) = collections::checked_pair(child, ty) {
                let pair = Call {
                    op: Op::Pack(vec![]),
                    args: values.iter().map(|v| v.ty.clone()).collect(),
                    ret: ty.clone(),
                };
                return self.construct(&pair, &[], None, &values);
            }
            // An in-bounds try_get keeps the raw word, even for Some(0).
            // Ambiguous Void/Val payloads have an explicit local pair.
            if let (Ty::Val, Term::Wrapped(item), Ty::Option(t)) = (&child.ty, &*child.term, ty) {
                if item.ty == **t && item.ty.tag().is_some_and(|tag| Some(tag) != Ty::Void.tag()) {
                    return self.convert(item, ty, live, true);
                }
            }
        }
        let value = member(parent, id, ty, &mut 256);
        // Only a live projection has this type. In a conditional enum,
        // field 1 might be a bool here but an unrestricted u32 on the
        // other arm. Never apply this arm's input facts to that payload.
        if !matches!(&*parent.term, Term::Record(_)) {
            let first = self.domain.len();
            self.input(ty, value.raw.clone());
            for fact in &mut self.domain[first..] {
                *fact = live.implies(&*fact);
            }
        }
        value
    }

    fn apply(&mut self, c: &Call, args: Vec<Value>, live: &Bool) -> Res<Value> {
        let ret = &c.ret;
        if !matches!(
            c.op,
            Op::Wire(_) | Op::Render(Render::Val) | Op::IsVal(_) | Op::Check
        ) {
            for value in &args {
                value.require_live_value()?;
            }
        }
        Ok(match &c.op {
            Op::Check => args[0].clone(),
            Op::Literal(s) => Value::constant(ret.clone(), s),
            Op::Data(bytes) => self.data(ret, bytes),
            Op::SymbolFromText { short } => self.text_symbol(&args[0], live, *short),
            Op::SdkNeg(kind) => {
                // Coordinates of a point are decoded only when needed.
                // A field wrapper was already checked by its constructor.
                if kind.layout().unwrap().0 != 0 {
                    self.guard(
                        live,
                        function(&format!("canonical_y_{kind:?}"), &args).ne(0),
                    );
                }
                self.input(ret, function(&format!("sdk_neg_{kind:?}"), &args))
            }
            Op::Tally(op) => {
                let (ty, n) = c.args[0].array().unwrap();
                let base = Value {
                    ty: Ty::Vec(Box::new(ty.clone())),
                    ..args[0].clone()
                };
                let mut total = Int::from(0);
                for i in 0..n {
                    let index = Value::constant(Ty::U32, &i.to_string());
                    let mut v = self.collection("vec_get", &[base.clone(), index], ty, live);
                    let mut target = args[1].clone();
                    if let Ty::NonZero(t) = ty {
                        v.ty = *t.clone();
                        target.ty = *t.clone();
                    }
                    total += self.arithmetic(op, &v, &target, &Ty::Bool, live).raw;
                }
                Value::atom(Ty::U32, total)
            }
            Op::Unicode(table) => {
                let slot = args.get(1).map_or(0, |v| v.raw.as_u64().unwrap() as u32);
                if let Some(x) = args[0].raw.simplify().as_u64() {
                    Value::atom(Ty::U32, Int::from(table.lookup(x as u32, slot)))
                } else {
                    // Dynamic table values are opaque functions. Only
                    // the range and equality on equal arguments are used.
                    let raw = self.lookups.observe(*table, slot, &args, live);
                    let (min, max) = match table {
                        Unicode::Properties => (0, 255),
                        Unicode::Sigma => (0, 2),
                        _ if slot == 3 => (1, 3),
                        _ => (0, 0x10ffff),
                    };
                    self.domain.push(all(&[raw.ge(min), raw.le(max)]));
                    Value::atom(Ty::U32, raw)
                }
            }
            Op::Bits(op) => self.bits(op, &args, ret),
            Op::Wire(op) => self.wire(op, &args),
            // A vector can include objects. Their element handles are
            // allocated when read, even on two reads of the same vector.
            Op::Render(Render::ValList) => {
                let mut out = self.fresh(ret, "debug_values");
                let size = collections::len(&out);
                self.domain
                    .push(collections::len(&args[0]).eq(0).implies(size.eq(5)));
                // Keep the observed length on the byte view too. Contents
                // remain opaque across all string and byte representations.
                out.term = Rc::new(Term::Collection("debug_values".into(), args, size));
                out
            }
            Op::Render(Render::AuthArgs(_)) => self.fresh(ret, "debug_auth_args"),
            Op::Render(Render::ValLists(_) | Render::AuthLists(_)) => {
                // Each template position is read independently, even if
                // two positions refer to the same input vector.
                let mut parts = Vec::new();
                for (i, input) in args.into_iter().enumerate() {
                    let mut part = self.fresh(&Ty::Bytes, "debug_fragment");
                    let size = collections::len(&part);
                    if !matches!(&c.op, Op::Render(Render::AuthLists(fields))
                        if matches!(fields[i], DebugField::Arguments { .. }))
                    {
                        self.domain
                            .push(collections::len(&input).eq(0).implies(size.eq(5)));
                    }
                    part.term = Rc::new(Term::Collection("debug_values".into(), vec![input], size));
                    parts.push(part);
                }
                self.collection("vec_literal", &parts, ret, live)
            }
            Op::Render(how) => {
                // Debug of a Val may reveal the guest's transient handle.
                // Equal object contents do not determine these bytes.
                // Keep the text opaque unless the full input is known.
                let input = match how {
                    Render::Val => Value::atom(Ty::U64, self.payload(&args[0])),
                    _ => args[0].clone(),
                };
                let raw = function(&format!("render_{how:?}_{:?}", input.ty), &[input]);
                // A successful renderer returns guest Bytes. Keep the
                // nonnegative u32 size when the temporary text is viewed
                // as bytes again for concatenation.
                let mut out = self.input(&Ty::Bytes, raw);
                let size = collections::len(&out);
                out.ty = ret.clone();
                out.term = Rc::new(Term::Collection("debug_text".into(), args, size));
                out
            }
            Op::IsVal(literal) => {
                if let (None, Term::Wrapped(inner)) = (literal, &*args[0].term) {
                    if matches!(inner.ty, Ty::Option(_)) {
                        return Ok(Value::boolean(inner.present().not()));
                    }
                }
                // The exact payload distinguishes an immediate u32 (even
                // zero) from a Boolean or Void. Equality of independently
                // boxed mathematical values cannot establish that fact.
                if matches!(
                    &*args[0].term,
                    Term::Wire(_) | Term::Raw(_) | Term::Choice(..)
                ) || matches!(&*args[0].term, Term::Wrapped(v)
                    if matches!(v.ty, Ty::Void | Ty::Bool | Ty::U32 | Ty::I32))
                {
                    return Ok(Value::boolean(
                        self.payload(&args[0]).eq(literal.map_or(2, i64::from)),
                    ));
                }
                let value = match literal {
                    None => Value::constant(Ty::Void, "0"),
                    Some(b) => Value::constant(Ty::Bool, if *b { "1" } else { "0" }),
                };
                let boxed = self.convert(&value, &Ty::Val, live, false);
                Value::boolean(args[0].eq(&boxed))
            }
            Op::Accepts(ty) => {
                // A generated contract error conversion checks the complete
                // Error word. A matching high code from Storage or Auth is
                // not a Contract variant. Val downcasts keep their own model.
                if let Ty::Named(name) = ty {
                    let error = match (&args[0].ty, &*args[0].term) {
                        (Ty::Val, Term::Wrapped(inner)) => inner,
                        _ => &args[0],
                    };
                    if let (Ty::Error | Ty::InvokeError, Data::Enum(codes, true)) =
                        (&error.ty, &self.program.defs.types[name])
                    {
                        let matches = codes
                            .values()
                            .map(|code| error.raw.eq((u64::from(*code) << 32) | 3))
                            .collect::<Vec<_>>();
                        return Ok(Value::boolean(any(&matches)));
                    }
                }
                if resolves_symbol(ty, &self.program.defs, &mut BTreeSet::new()) {
                    self.guard(
                        live,
                        function(&format!("symbol_lookup_returns_{ty:?}"), &args).ne(0),
                    );
                }
                self.guard_unpack(&args[0], ty, live);
                self.trial = Some(vec![]);
                self.convert(&args[0], ty, live, false);
                Value::boolean(all(&self.trial.take().unwrap()))
            }
            Op::CopyBytes(bytes) => {
                let mut parts = args;
                parts.push(self.data(&Ty::Bytes, bytes));
                self.collection("bytes_copy", &parts, ret, live)
            }
            Op::CopySlice => self.collection("bytes_copy", &args, ret, live),
            // The full typed array is copied in order. The enclosing
            // operation clears local_bits, so the old handle is never
            // used to establish the identity of the new SDK object.
            Op::FreshVector | Op::FreshBytes => args[0].clone(),
            Op::ExtendSlice => {
                // After i successful pushes the destination is its original
                // prefix followed by source[0..i]. Every live read is in
                // range. The final length guard covers every shorter prefix.
                let empty = collections::len(&args[1]).eq(0);
                let active = all(&[live.clone(), empty.not()]);
                let extended = self.collection("vec_append", &args, ret, &active);
                Value::join(&empty, &empty.simplify(), &args[0], &extended)
            }
            Op::Representation => {
                // The symbolic enum uses the declared discriminant, while
                // the SDK uses a tagged Error. Wasm already carries the word.
                if matches!(args[0].ty, Ty::Named(_)) && matches!(ret, Ty::Error | Ty::InvokeError)
                {
                    self.input(ret, &args[0].raw * (1i64 << 32) + 3)
                } else if matches!(args[0].ty, Ty::Error | Ty::InvokeError)
                    && matches!(ret, Ty::Named(_))
                {
                    // Only the accepted path has a declared variant. Do not
                    // constrain a rejected code on the other branch.
                    Value::atom(ret.clone(), args[0].raw.div(1i64 << 32).modulo(1i64 << 32))
                } else if let (Ty::Curve(kind), Ty::U256) = (&args[0].ty, ret) {
                    // The typed value is post-deserialization. This also
                    // covers members decoded on a lazy collection read.
                    let modulus = kind.scalar_modulus().unwrap().parse::<Int>().unwrap();
                    self.input(ret, args[0].raw.modulo(&modulus))
                } else if matches!((&args[0].ty, ret),
                    (Ty::Vec(a), Ty::Vec(b)) if **a == Ty::Val || **b == Ty::Val)
                {
                    collections::vector_view(&args[0], ret)
                } else if let Some(output) = args[0].stored_byte_view(ret) {
                    output
                } else if let Some(output) = self.sparse_output(&args[0], ret, live) {
                    output
                } else if ret.sequence_storage().is_some()
                    || args[0].ty.sequence_storage().is_some()
                    || matches!(ret, Ty::BytesBuffer(_))
                    || matches!(ret, Ty::HeapMap(..) | Ty::HeapSet(_))
                    || matches!(args[0].ty, Ty::HeapMap(..) | Ty::HeapSet(_))
                    || matches!(
                        ret,
                        Ty::Boxed(_) | Ty::Pinned(_) | Ty::AnyBox(..) | Ty::NonZero(_)
                    )
                    || matches!(
                        args[0].ty,
                        Ty::Boxed(_) | Ty::Pinned(_) | Ty::AnyBox(..) | Ty::NonZero(_)
                    )
                    || ret.arithmetic_wrapper().is_some()
                    || args[0].ty.arithmetic_wrapper().is_some()
                    || ret.parse_tag()
                    || ret.string_storage()
                    || args[0].ty.string_storage()
                    || matches!(ret, Ty::FromUtf16Error | Ty::ConversionError(_))
                    || args[0].ty.parse_tag()
                    || matches!(ret, Ty::Text(_) | Ty::Utf8Chunk(_) | Ty::Utf8Error)
                    || matches!(ret, Ty::SolStruct(_) | Ty::SolBytes32 | Ty::SolUint256)
                    || matches!(
                        args[0].ty,
                        Ty::SolStruct(_) | Ty::SolBytes32 | Ty::SolUint256
                    )
                    || matches!(args[0].ty, Ty::Text(_) | Ty::Utf8Chunk(_) | Ty::Utf8Error)
                {
                    Value {
                        ty: ret.clone(),
                        ..args[0].clone()
                    }
                } else if let Ty::Tuple(types) = &args[0].ty {
                    // No new host vector is needed. Model the fields in
                    // order so proof obligations still see the exact args.
                    let mut values = Vec::with_capacity(types.len());
                    for (i, ty) in types.iter().enumerate() {
                        let item = self.select_field(&args[0], &i.to_string(), ty, live);
                        values.push(self.convert(&item, &Ty::Val, live, false));
                    }
                    self.collection("vec_literal", &values, ret, live)
                } else {
                    self.input(ret, args[0].raw.clone())
                }
            }
            Op::CheckedRangeSum => {
                // Keep the widened operations in the source projection as
                // well as in the exact SMT expression for the lifted code.
                let wide = Ty::U64;
                let n = self.convert(&args[0], &wide, live, false);
                let square = self.arithmetic("*", &n, &n, &wide, live);
                let twice = self.arithmetic("-", &square, &n, &wide, live);
                let two = Value::constant(Ty::U64, "2");
                let sum = self.arithmetic("/", &twice, &two, &wide, live);
                self.convert(&sum, ret, live, false)
            }
            Op::IntCast => math::truncate(ret, &args[0].raw),
            Op::Convert | Op::Wrap => self.convert(&args[0], ret, live, c.op == Op::Wrap),
            Op::Arithmetic(op) => self.arithmetic(op, &args[0], &args[1], ret, live),
            Op::CarryProduct(part) | Op::CarrySum { part, .. } => {
                let ty = &args[0].ty;
                let width = ty.integer().unwrap().0;
                let base: Int = (ethnum::U256::ONE << width).to_string().parse().unwrap();
                let (exact, hi) = if let Op::CarrySum { subtract, .. } = &c.op {
                    // The incoming Boolean is 0 or 1. Test the mathematical
                    // result before reducing the low word modulo 2^width.
                    let rhs = &args[1].raw + &args[2].raw;
                    if *subtract {
                        let difference = &args[0].raw - rhs;
                        let borrow = Value::boolean(difference.lt(0));
                        (difference, borrow)
                    } else {
                        let sum = &args[0].raw + rhs;
                        let carry = Value::boolean(sum.ge(&base));
                        (sum, carry)
                    }
                } else {
                    // MAX² + 2*MAX = 2^(2w) - 1, so two unsigned words
                    // represent the exact sum without intermediate narrowing.
                    let product = &args[0].raw * &args[1].raw + &args[2].raw + &args[3].raw;
                    let high = Value::atom(ty.clone(), product.div(&base));
                    (product, high)
                };
                let lo = Value::atom(ty.clone(), exact.modulo(&base));
                match part {
                    CarryPart::Low => lo,
                    CarryPart::High => hi,
                    CarryPart::Pair => {
                        let fields = [lo, hi];
                        let record = self.construct(c, &[], None, &fields);
                        self.assembled(record, &fields, live)
                    }
                }
            }
            Op::Storage(k, id) if id == "live_until" => self.deadline(k, &args, live),
            Op::Storage(k, id) => self.storage(c, k, id, &args, live),
            Op::Optional(kind) => {
                // A failed checked operation returns None. Its internal checks
                // must not exclude that execution from the enclosing proof.
                self.trial = Some(Vec::new());
                let v = match kind {
                    Optional::Lookup(id, t) => self.collection(id, &args, t, live),
                    Optional::Narrow(t) => self.convert(&args[0], t, live, false),
                    Optional::Arithmetic(op) => {
                        self.arithmetic(op, &args[0], &args[1], &c.args[0], live)
                    }
                };
                let valid = all(&self.trial.take().unwrap());
                if matches!(ret, Ty::LocalOption(_)) {
                    return Ok(self.lookup_pair(c, &valid, v));
                }
                let found = all(&[live.clone(), valid.clone()]);
                let some = self.convert(&v, ret, &found, true);
                Value::choose(&valid, &some, &Value::constant(ret.clone(), "0"))
            }
            Op::Host(id) | Op::ExplicitHost(id) => self.host(id, c, &args, live)?,
            Op::Event(_) | Op::Publish | Op::External(_) => {
                self.track(live, &c.op, &args);
                if let (Op::External(call), Some(_)) = (&c.op, &self.linked) {
                    return self.linked_call(call, &args, live);
                }
                let result = if ret == &Ty::Void {
                    Value::void()
                } else {
                    self.fresh(ret, "call")
                };
                if let Op::External(invocation) = &c.op {
                    // A non-fallible host call cannot return an error as
                    // a successful response. A try_call can.
                    if !invocation.fallible {
                        let failed = self.has_wire_tag(&result, &Ty::Error);
                        self.domain.push(live.implies(failed.not()));
                    }
                    self.responses.push(result.clone())
                }
                result
            }
            Op::Guard(..) | Op::Assert => {
                if live.simplify().as_bool() == Some(true) {
                    self.equalities.extend(args[0].equalities());
                }
                if let Op::Guard(code, _) = &c.op {
                    self.guarded_error(live, *code, &args);
                }
                self.guard(live, args[0].test());
                Value::constant(ret.clone(), "0")
            }
            Op::Pack(_) if *ret == Ty::Bytes => {
                let words = args
                    .into_iter()
                    .map(|v| Value { ty: Ty::U32, ..v })
                    .collect::<Vec<_>>();
                self.collection("bytes_literal", &words, ret, live)
            }
            Op::Pack(_) if matches!(ret, Ty::Vec(_)) => {
                self.collection("vec_literal", &args, ret, live)
            }
            Op::Pack(fields) => {
                let record = self.construct(c, fields, None, &args);
                self.assembled(record, &args, live)
            }
            Op::Variant(id) => {
                let record = self.construct(c, &[], Some(id), &args);
                self.assembled(record, &args, live)
            }
            Op::Field(id) => self.select_field(&args[0], id, ret, live),
            Op::IsSome => match &*args[0].term {
                Term::Stored(present, inner) => {
                    let mut test = Value::boolean(present.clone());
                    test.term = Rc::new(Term::Present(inner.clone()));
                    test
                }
                _ => Value::boolean(args[0].present()),
            },
            Op::Failure => self.failure(&args[0], ret, live),
            Op::IsContractError => Value::boolean(args[0].raw.modulo(1i64 << 32).eq(3)),
            Op::MakeError(kind) => self.input(
                ret,
                &args[0].raw * (1i64 << 32) + ((i64::from(*kind) << 8) | 3),
            ),
            Op::ErrorIs(kind) => Value::boolean(
                args[0]
                    .raw
                    .modulo(1i64 << 32)
                    .eq((i64::from(*kind) << 8) | 3),
            ),
            Op::ErrorCode => self.input(ret, args[0].raw.div(1i64 << 32).modulo(1i64 << 32)),
            Op::UnwrapError => {
                self.guard(live, args[0].present().not());
                self.input(ret, function(&format!("unbox_{ret:?}"), &args[..1]))
            }
            Op::Unwrap | Op::Or => {
                if let Term::Stored(present, value) = &*args[0].term {
                    if args.len() == 1 {
                        self.guard(live, present.clone());
                        return Ok(value.clone());
                    }
                    return Ok(Value::choose(present, value, &args[1]));
                }
                let some = args[0].present();
                if let Term::Wrapped(inner) = &*args[0].term {
                    return Ok(inner.clone());
                }
                let mut value = self.input(ret, function(&format!("unbox_{ret:?}"), &args[..1]));
                if self.program.defs.forwards_val(&args[0].ty) {
                    // On the successful arm the wire tag cannot be the
                    // sentinel. This says nothing about a local Some(Void)
                    // or the fallback selected by unwrap_or.
                    let bits = self.fresh(&Ty::U64, "unwrapped_val").raw;
                    let valid = if matches!(args[0].ty, Ty::Option(_)) {
                        bits.ne(2)
                    } else {
                        bits.modulo(256).ne(3)
                    };
                    self.domain
                        .push(all(&[live.clone(), some.clone()]).implies(valid));
                    value.term = Rc::new(Term::Wire(bits));
                }
                if args.len() == 1 {
                    self.guard(live, some);
                    value
                } else {
                    Value::choose(&some, &value, &args[1])
                }
            }
        })
    }

    pub(super) fn block(&mut self, code: &[Step], frame: &mut Frame) -> Res<Value> {
        Ok(self.stack_values(code, frame)?.pop().unwrap())
    }

    fn stack_values(&mut self, code: &[Step], frame: &mut Frame) -> Res<Vec<Value>> {
        let mut values = Vec::new();
        for step in code {
            self.steps += 1;
            if self.steps > 50000 {
                return Err("contract exceeds the symbolic instruction limit".into());
            }
            match step {
                Step::Get(i) => values.push(frame.locals[*i as usize].clone()),
                Step::Set(i) => frame.locals[*i as usize] = values.pop().unwrap(),
                Step::Drop => {
                    values.pop();
                }
                Step::Invoke(id) => {
                    let m = self.program.methods.iter().find(|m| &m.name == id).unwrap();
                    let n = self.program.defs.functions[id].args.len();
                    let args = values.split_off(values.len() - n);
                    values.push(self.invoke(m, args, frame.live.clone())?);
                }
                Step::Call(c) => {
                    let args = values.split_off(values.len() - c.args.len());
                    // An unrolled loop still visits the suffix after a
                    // constant break. Observations there (e.g. a byte at
                    // end of input) are not assumptions on live values.
                    let first = self.domain.len();
                    let mut value = self.apply(c, args, &frame.live)?;
                    // A projection through a host object may allocate a
                    // fresh guest handle. Keep identity only for direct
                    // construction, checks, casts and register selection.
                    // A completed sparse Result only changes the static
                    // type of this register. No host read occurs here.
                    let forwarded = c.op == Op::Representation
                        && c.args.as_slice() == [Ty::Val]
                        && self.sparse_result(&c.ret);
                    if !forwarded
                        && !matches!(
                            c.op,
                            Op::Data(_)
                            | Op::SymbolFromText { .. }
                            // Restoring the exact payload is a register
                            // operation, even when the word names an object.
                            | Op::Wire(Wire::FromPayload)
                            | Op::Check
                            | Op::Convert
                            | Op::Wrap
                            // An empty slice forwards the exact receiver.
                            // A nonempty extension has no known handle.
                            | Op::ExtendSlice
                            | Op::Failure
                            | Op::Arithmetic(_)
                        )
                    {
                        value.local_bits = None;
                    }
                    if value.ty == Ty::Val && value.local_bits.is_none() {
                        // A single host result copied to multiple locals
                        // always retains that particular returned word.
                        value.local_bits = Some(self.payload(&value));
                    }
                    values.push(value);
                    if self.domain.len() > first && frame.live.simplify().as_bool() == Some(false) {
                        self.domain.truncate(first);
                    }
                }
                Step::Result => values.push(self.result.clone()),
                Step::Response(i) => {
                    let (available, value) = self
                        .declared_responses
                        .get(*i)
                        .and_then(Option::as_ref)
                        .ok_or("missing external response")?;
                    if available.as_bool() != Some(true) {
                        let reply = self
                            .method
                            .rules
                            .iter()
                            .filter(|r| r.kind == "calls")
                            .flat_map(|r| &r.effects)
                            .nth(*i)
                            .and_then(|r| r.reply.clone())
                            .unwrap_or_else(|| i.to_string());
                        self.obligations.push(Obligation {
                            origin: Origin::Rule(self.current_rule),
                            label: format!("response({reply}) is used on a path without its call"),
                            holds: all(&self.guards).implies(frame.live.implies(available)),
                        });
                    }
                    values.push(value.clone());
                }

                Step::Old(code) => {
                    let phase = self.phase;
                    if !matches!(phase, Phase::Precondition | Phase::Case) {
                        self.phase = Phase::Before;
                    }
                    values.push(self.block(code, frame)?);
                    self.phase = phase;
                }
                Step::Block(body) => {
                    let start = frame.departures.len();
                    let mut result = self.block(body, frame)?;
                    for mut exit in frame.departures.split_off(start) {
                        if exit.level > 0 {
                            exit.level -= 1;
                            frame.departures.push(exit);
                            continue;
                        }
                        let reduced = exit.when.simplify();
                        result = Value::join(&exit.when, &reduced, &exit.value, &result);
                        for (slot, captured) in frame.locals.iter_mut().zip(exit.locals) {
                            *slot = Value::join(&exit.when, &reduced, &captured, slot);
                        }
                        frame.live = any(&[frame.live.clone(), exit.when]).simplify();
                    }
                    values.push(result);
                }
                Step::Leave(level) => {
                    // Charge for snapshots as well as instructions to bound
                    // memory on nested, unrolled early exits.
                    self.steps += frame.locals.len();
                    frame.departures.push(Departure {
                        level: *level,
                        when: frame.live.clone(),
                        value: values.last().unwrap().clone(),
                        locals: frame.locals.clone(),
                    });
                    frame.live = boolean(false);
                }
                Step::Return => {
                    frame
                        .returned
                        .push((frame.live.clone(), values.last().unwrap().clone()));
                    frame.live = boolean(false);
                }
                Step::If(yes, no) => {
                    if self.phase == Phase::Body {
                        self.branches += 1;
                    }
                    let condition = values.pop().unwrap();
                    let test = condition.test();
                    let live = frame.live.clone();
                    let returns = frame.returned.len();
                    let exits = frame.departures.len();
                    let mut other = Frame {
                        locals: frame.locals.clone(),
                        live: all(&[frame.live.clone(), test.not()]),
                        returned: vec![],
                        departures: vec![],
                    };
                    frame.live = all(&[frame.live.clone(), test.clone()]);
                    let a = self.block(yes, frame)?;
                    let b = self.block(no, &mut other)?;
                    // A non-fallthrough arm has already captured its result
                    // or loop exit. Joining its uninitialized slots with the
                    // surviving payload loses the collection construction.
                    let joined = frame.returned.len() == returns
                        && other.returned.is_empty()
                        && frame.departures.len() == exits
                        && other.departures.is_empty();
                    let reduced = test.simplify();
                    if !joined && frame.live.simplify().as_bool() == Some(false) {
                        frame.locals = other.locals;
                    } else if joined || other.live.simplify().as_bool() != Some(false) {
                        for (local, alt) in frame.locals.iter_mut().zip(other.locals) {
                            *local = Value::join(&test, &reduced, local, &alt);
                        }
                    }
                    // Both arms rejoin on the same path unless an explicit
                    // return exited this function. Keep that fact intact even
                    // when the branch contains a whole bounded loop.
                    frame.live = if joined {
                        live
                    } else {
                        any(&[frame.live.clone(), other.live]).simplify()
                    };
                    frame.returned.extend(other.returned);
                    frame.departures.extend(other.departures);
                    let mut result = match &*condition.term {
                        // Returning the stored value unchanged, or a literal
                        // for a missing entry, is precisely get().unwrap_or.
                        // Keep arithmetic in either arm as its own path.
                        Term::Present(original)
                            if a.raw == original.raw && matches!(&*b.term, Term::Constant(_)) =>
                        {
                            Value::choose(&test, &a, &b)
                        }
                        _ => Value::join(&test, &reduced, &a, &b),
                    };
                    if a.ty == Ty::Bool && b.ty == Ty::Bool {
                        if b.raw.as_i64() == Some(0) {
                            result.term = Rc::new(Term::Binary("&&".into(), condition, a));
                        } else if a.raw.as_i64() == Some(1) {
                            result.term = Rc::new(Term::Binary("||".into(), condition, b));
                        }
                    }
                    values.push(result);
                }
                Step::Bounded(test, body, n) => {
                    values.push(self.block(&unroll(test, body, *n), frame)?);
                }
                Step::While(..) => values.push(match self.zip {
                    Some(plan) => plan.resume(self, frame, step)?,
                    None if self.fold.is_none() => debug::resume(self, frame, step)?,
                    None => iteration::fold::resume(self, frame, step)?,
                }),
            }
        }
        Ok(values)
    }

    pub(super) fn invoke(&mut self, m: &Method, locals: Vec<Value>, live: Bool) -> Res<Value> {
        Ok(self.invoke_frame(m, locals, live)?.0)
    }

    pub(super) fn invoke_frame(
        &mut self,
        m: &Method,
        mut locals: Vec<Value>,
        live: Bool,
    ) -> Res<(Value, Vec<Value>)> {
        if self.stack.contains(&m.name) || self.stack.len() >= 48 {
            return Err(format!(
                "cannot verify recursive or deeply nested call to {}",
                m.name
            ));
        }
        self.stack.push(m.name.clone());
        locals.resize_with(m.locals.len(), Value::void);
        let mut frame = Frame {
            locals,
            live,
            returned: vec![],
            departures: vec![],
        };
        let mut value = self.block(&m.code, &mut frame)?;
        for (test, result) in frame.returned {
            value = Value::choose(&test, &result, &value);
        }
        self.stack.pop();
        Ok((value, frame.locals))
    }

    pub(super) fn spec(&mut self, code: &[Step], phase: Phase) -> Res<Vec<Value>> {
        self.spec_on(code, phase, boolean(true))
    }

    pub(super) fn spec_on(&mut self, code: &[Step], phase: Phase, live: Bool) -> Res<Vec<Value>> {
        // Clause-local slots can be used inside branches and old(). Each
        // evaluation starts with fresh scratch storage and original inputs.
        fn needed(code: &[Step]) -> usize {
            code.iter()
                .map(|s| match s {
                    Step::Set(i) => *i as usize + 1,
                    Step::Old(inner) | Step::Block(inner) => needed(inner),
                    Step::If(yes, no) | Step::Bounded(yes, no, _) => needed(yes).max(needed(no)),
                    _ => 0,
                })
                .max()
                .unwrap_or(0)
        }
        self.phase = phase;
        let mut locals = self.args.clone();
        locals.resize_with(locals.len().max(needed(code)), Value::void);
        let mut frame = Frame {
            locals,
            live,
            returned: vec![],
            departures: vec![],
        };
        self.stack_values(code, &mut frame)
    }
}

// Follow a field through a conditional update. Preserve the condition
// for the source theorem even when it selects an entire record. Bound
// shared subtrees, falling back to the same uninterpreted field accessor.
fn member(v: &Value, id: &str, ty: &Ty, remaining: &mut usize) -> Value {
    match &*v.term {
        Term::Record(fields) => {
            if let Some((_, child)) = fields.iter().find(|(name, _)| name == id) {
                if &child.ty == ty {
                    return child.clone();
                }
                // TryFromVal stores the input Val alongside its conversion
                // flag. On the Ok projection, a word boxed from this exact
                // type has the same inverse as an ordinary Val downcast.
                // Leave the flag, live guard and all other tags untouched.
                if let (Ty::LocalResult(ok, err), Ty::Val) = (&v.ty, &child.ty) {
                    if id == "1"
                        && matches!(
                            **err,
                            Ty::OpaqueError | Ty::ConversionError(types::ConversionKind::Sdk)
                        )
                        && &**ok == ty
                    {
                        if let Term::Wrapped(inner) = &*child.term {
                            if &inner.ty == ty {
                                return inner.clone();
                            }
                        }
                        // A dynamic word is a Val identity, not its integer
                        // payload. The successful arm uses the same decoder
                        // as Accepts. Its flag and the Err arm are unchanged.
                        if matches!(ty, Ty::Bool | Ty::U32 | Ty::I32) {
                            let decoded =
                                function(&format!("unbox_{ty:?}"), std::slice::from_ref(child));
                            return Value::atom(ty.clone(), decoded);
                        }
                    }
                }
                // A try_call stores one Error word for both arms of the
                // inner failure result. Its successful typed projection
                // is the declared enum, not the entire tagged host word.
                if id == "1"
                    && matches!(child.ty, Ty::Error | Ty::InvokeError)
                    && matches!(ty, Ty::Named(_))
                    && matches!(&v.ty, Ty::LocalResult(ok, err) if **ok == *ty && **err == Ty::InvokeError)
                {
                    return Value::atom(ty.clone(), child.raw.div(1i64 << 32).modulo(1i64 << 32));
                }
            }
        }
        Term::Choice(test, yes, no) if *remaining > 0 => {
            *remaining -= 1;
            let a = member(yes, id, ty, remaining);
            let b = member(no, id, ty, remaining);
            return Value::branch(test, &a, &b);
        }
        _ => {}
    }
    Value::atom(ty.clone(), field(v, id))
}

pub(super) fn field(v: &Value, id: &str) -> Int {
    function(&format!("field_{:?}_{id}", v.ty), std::slice::from_ref(v))
}
