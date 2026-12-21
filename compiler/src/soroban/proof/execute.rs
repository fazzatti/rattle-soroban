//! Symbolic execution with guarded side effects. Each storage access uses
//! the actual key. Writes override earlier state only when their keys alias.
use super::*;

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

fn same_key(a: &[Value], b: &[Value]) -> Bool {
    all(&a.iter().zip(b).map(|(x, y)| x.eq(y)).collect::<Vec<_>>())
}

impl Value {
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
    fn storage(&mut self, c: &Call, key: &str, id: &str, args: &[Value], live: &Bool) -> Value {
        let slot = &self.program.defs.storage[key];
        let count = slot.keys.len();
        let keys = &args[..count];
        self.track(live, &c.op, args);
        if !matches!(id, "read" | "get" | "get_or" | "has" | "lookup") {
            return Value::void();
        }
        let mut present = self.input(&Ty::Bool, function(&format!("has_{key}"), keys));
        let mut value = self.input(&slot.value, function(&format!("initial_{key}"), keys));
        if matches!(self.phase, Phase::Body | Phase::After) {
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
        match id {
            "has" => present,
            "lookup" => {
                let some =
                    self.convert(&value, &c.ret, &all(&[live.clone(), present.test()]), true);
                let mut entry =
                    Value::choose(&present.test(), &some, &Value::constant(c.ret.clone(), "0"));
                entry.term = Rc::new(Term::Stored(present.test(), value));
                entry
            }
            "get_or" => Value::choose(&present.test(), &value, &args[count]),
            "get" | "read" if slot.value.integer().is_some() || slot.value == Ty::Bool => {
                if id == "get" {
                    self.guard(live, present.test());
                }
                // A required lookup and get_or(0) see the same scalar on
                // every path where both succeed. Use one stable input for
                // the theorem, independent of guards learned later.
                Value::choose(
                    &present.test(),
                    &value,
                    &Value::constant(slot.value.clone(), "0"),
                )
            }
            _ => {
                self.guard(live, present.test());
                value
            }
        }
    }

    fn host(&mut self, id: &str, c: &Call, args: &[Value], live: &Bool) -> Res<Value> {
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
        if id == "fail_with_error" {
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
        if host::observer(id)
            || id.starts_with("map_")
            || id.starts_with("vec_")
            || id.starts_with("bytes_")
        {
            return Ok(self.collection(id, args, &c.ret, live));
        }
        let output = match id {
            "get_ledger_sequence"
            | "get_ledger_timestamp"
            | "get_ledger_version"
            | "get_current_contract_address"
            | "get_ledger_network_id"
            | "get_max_live_until_ledger" => self.input(&c.ret, Int::new_const(id)),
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
                let result = self.fresh(&c.ret, id);
                let correct = collections::len(&result).eq(size);
                if matches!(c.ret, Ty::BytesN(_)) {
                    self.guard(live, correct);
                } else {
                    self.domain.push(live.implies(correct));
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
        let next = self.constants.len() as i64 + 1;
        let key = *self.constants.entry(bytes.to_vec()).or_insert(next);
        let mut v = Value::atom(ty.clone(), Int::from(key));
        if matches!(ty, Ty::BytesN(_) | Ty::Bytes) {
            v.term = Rc::new(Term::Bytes(bytes.to_vec()));
        }
        self.literal_size(&v, bytes.len());
        v
    }

    fn select_field(&mut self, parent: &Value, id: &str, ty: &Ty) -> Value {
        let value = member(parent, id, ty, &mut 256);
        // Only the selected field has this type. Range assumptions on both
        // arms could constrain inactive payloads of a different variant.
        if !matches!(&*parent.term, Term::Record(_)) {
            self.input(ty, value.raw.clone());
        }
        value
    }

    fn apply(&mut self, c: &Call, args: Vec<Value>, live: &Bool) -> Res<Value> {
        let ret = &c.ret;
        Ok(match &c.op {
            Op::Check => args[0].clone(),
            Op::Literal(s) => Value::constant(ret.clone(), s),
            Op::Data(bytes) => self.data(ret, bytes),
            Op::IsVal(literal) => {
                let value = match literal {
                    None => Value::constant(Ty::Void, "0"),
                    Some(b) => Value::constant(Ty::Bool, if *b { "1" } else { "0" }),
                };
                let boxed = self.convert(&value, &Ty::Val, live, false);
                Value::boolean(args[0].eq(&boxed))
            }
            Op::Accepts(ty) => {
                if resolves_symbol(ty, &self.program.defs, &mut BTreeSet::new()) {
                    self.guard(
                        live,
                        function(&format!("symbol_lookup_returns_{ty:?}"), &args).ne(0),
                    );
                }
                self.trial = Some(vec![]);
                self.convert(&args[0], ty, live, false);
                Value::boolean(all(&self.trial.take().unwrap()))
            }
            Op::CopyBytes(bytes) => {
                let mut parts = args;
                parts.push(self.data(&Ty::Bytes, bytes));
                self.collection("bytes_copy", &parts, ret, live)
            }
            Op::Representation => {
                if let Ty::Tuple(types) = &args[0].ty {
                    // No new host vector is needed. Model the fields in
                    // order so proof obligations still see the exact args.
                    let mut values = Vec::with_capacity(types.len());
                    for (i, ty) in types.iter().enumerate() {
                        let item = self.select_field(&args[0], &i.to_string(), ty);
                        values.push(self.convert(&item, &Ty::Val, live, false));
                    }
                    self.collection("vec_literal", &values, ret, live)
                } else {
                    self.input(ret, args[0].raw.clone())
                }
            }
            Op::IntCast => math::truncate(ret, &args[0].raw),
            Op::Convert | Op::Wrap => self.convert(&args[0], ret, live, c.op == Op::Wrap),
            Op::Arithmetic(op) => self.arithmetic(op, &args[0], &args[1], ret, live),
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
                let found = all(&[live.clone(), valid.clone()]);
                let some = self.convert(&v, ret, &found, true);
                Value::choose(&valid, &some, &Value::constant(ret.clone(), "0"))
            }
            Op::Host(id) => self.host(id, c, &args, live)?,
            Op::Event(_) | Op::External(_) => {
                self.track(live, &c.op, &args);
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
                self.guard(live, args[0].test());
                Value::constant(ret.clone(), "0")
            }
            Op::Pack(_) if matches!(ret, Ty::Vec(_)) => {
                self.collection("vec_literal", &args, ret, live)
            }
            Op::Pack(fields) => self.construct(c, fields, None, &args),
            Op::Variant(id) => self.construct(c, &[], Some(id), &args),
            Op::Field(id) => self.select_field(&args[0], id, ret),
            Op::IsSome => match &*args[0].term {
                Term::Stored(present, inner) => {
                    let mut test = Value::boolean(present.clone());
                    test.term = Rc::new(Term::Present(inner.clone()));
                    test
                }
                _ => Value::boolean(args[0].present()),
            },
            Op::Failure => {
                let error = &args[0];
                let raw = function(&format!("err_{:?}", error.ty), &args);
                let value = Value::atom(ret.clone(), raw);
                self.domain.push(value.present().not());
                let code = function(
                    &format!("unbox_{:?}", error.ty),
                    std::slice::from_ref(&value),
                );
                self.domain.push(code.eq(&error.raw));
                value
            }
            // A remote host may supply any error category or u32 code.
            // Equal error values still have equal discriminants and codes.
            Op::IsContractError => Value::boolean(function("contract_error", &args).ne(0)),
            Op::ErrorCode => self.input(ret, function("error_code", &args)),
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
                let value = self.input(ret, function(&format!("unbox_{ret:?}"), &args[..1]));
                if args.len() == 1 {
                    self.guard(live, some);
                    value
                } else {
                    Value::choose(&some, &value, &args[1])
                }
            }
        })
    }

    fn block(&mut self, code: &[Step], frame: &mut Frame) -> Res<Value> {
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
                    values.push(self.apply(c, args, &frame.live)?);
                }
                Step::Result => values.push(self.result.clone()),
                Step::Response(i) => {
                    let (available, value) = self
                        .declared_responses
                        .get(*i)
                        .and_then(Option::as_ref)
                        .ok_or("missing external response")?;
                    if available.as_bool() != Some(true) {
                        self.obligations.push(Obligation {
                            origin: Origin::Rule(self.current_rule),
                            label: format!("response({i}) is used on a path without its call"),
                            holds: all(&self.guards).implies(frame.live.implies(available)),
                        });
                    }
                    values.push(value.clone());
                }

                Step::Old(code) => {
                    let phase = self.phase;
                    if phase != Phase::Precondition {
                        self.phase = Phase::Before;
                    }
                    values.push(self.block(code, frame)?);
                    self.phase = phase;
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
                    let mut other = Frame {
                        locals: frame.locals.clone(),
                        live: all(&[frame.live.clone(), test.not()]),
                        returned: vec![],
                    };
                    frame.live = all(&[frame.live.clone(), test.clone()]);
                    let a = self.block(yes, frame)?;
                    let b = self.block(no, &mut other)?;
                    for (local, alt) in frame.locals.iter_mut().zip(other.locals) {
                        *local = Value::branch(&test, local, &alt);
                    }
                    // Both arms rejoin on the same path unless an explicit
                    // return exited this function. Keep that fact intact even
                    // when the branch contains a whole bounded loop.
                    frame.live = if frame.returned.len() == returns && other.returned.is_empty() {
                        live
                    } else {
                        any(&[frame.live.clone(), other.live]).simplify()
                    };
                    frame.returned.extend(other.returned);
                    let mut result = match &*condition.term {
                        // Returning the stored value unchanged, or a literal
                        // for a missing entry, is precisely get().unwrap_or.
                        // Keep arithmetic in either arm as its own path.
                        Term::Present(original)
                            if a.raw == original.raw && matches!(&*b.term, Term::Constant(_)) =>
                        {
                            Value::choose(&test, &a, &b)
                        }
                        _ => Value::branch(&test, &a, &b),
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
                Step::While(..) => return Err("verification requires a finite loop bound".into()),
            }
        }
        Ok(values)
    }

    pub(super) fn invoke(&mut self, m: &Method, mut locals: Vec<Value>, live: Bool) -> Res<Value> {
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
        };
        let mut value = self.block(&m.code, &mut frame)?;
        for (test, result) in frame.returned {
            value = Value::choose(&test, &result, &value);
        }
        self.stack.pop();
        Ok(value)
    }

    pub(super) fn spec(&mut self, code: &[Step], phase: Phase) -> Res<Vec<Value>> {
        self.spec_on(code, phase, boolean(true))
    }

    pub(super) fn spec_on(&mut self, code: &[Step], phase: Phase, live: Bool) -> Res<Vec<Value>> {
        self.phase = phase;
        let mut frame = Frame {
            locals: self.args.clone(),
            live,
            returned: vec![],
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
            if let Some((_, child)) = fields.iter().find(|(name, x)| name == id && &x.ty == ty) {
                return child.clone();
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
