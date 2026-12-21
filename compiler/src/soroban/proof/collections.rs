//! Persistent values have no interior mutation. Resolve reads through the
//! updates that built a value, and use a shared function for unknown inputs.
//! Never assume anything about an element outside a vector's live range.
use super::*;

pub(crate) fn observer(id: &str) -> bool {
    matches!(
        id,
        "bytes_len"
            | "bytes_new"
            | "vec_new"
            | "map_new"
            | "vec_first_index_of"
            | "vec_last_index_of"
            | "vec_len"
            | "map_len"
            | "string_len"
            | "symbol_len"
            | "vec_get"
            | "map_get"
            | "map_key_by_pos"
            | "map_val_by_pos"
            | "map_has"
            | "bytes_get"
            | "vec_front"
            | "vec_back"
            | "bytes_front"
            | "bytes_back"
            | "get_address_from_muxed_address"
            | "get_id_from_muxed_address"
            | "get_delegated_signers_for_current_auth_check"
            | "create_executable_tag"
            | "compute_hash_sha256"
            | "compute_hash_keccak256"
            | "serialize_to_bytes"
            | "address_to_strkey"
            | "string_to_bytes"
            | "i256_val_to_be_bytes"
            | "u256_val_to_be_bytes"
    )
}

// A sequence of conditionals can share both children of an earlier
// expression. Bound visits per observation instead of expanding a DAG
// exponentially. Beyond the bound keep the same uninterpreted observer
// used for unknown inputs. This can lose a proof, never invent an element.
const VISITS: usize = 256;

pub(super) fn len(v: &Value) -> Int {
    let mut remaining = VISITS;
    length(v, &mut remaining)
}

fn length(v: &Value, remaining: &mut usize) -> Int {
    if let Term::Choice(test, yes, no) = &*v.term {
        if *remaining > 0 {
            *remaining -= 1;
            return test.ite(&length(yes, remaining), &length(no, remaining));
        }
    }
    if let Term::Collection(_, _, size) = &*v.term {
        return size.clone();
    }
    if let Term::Bytes(data) = &*v.term {
        return Int::from(data.len() as i64);
    }
    if let Ty::BytesN(n) = v.ty {
        return Int::from(n as i64);
    }
    function(&format!("length_{:?}", v.ty), std::slice::from_ref(v))
}

// Preserve the arithmetic behind a size change in the source projection.
// A fresh scalar for each length would make e.g. after + 1 == before
// unprovable even for a single successful pop. Bound expansion on shared
// collection trees just as we bound the arithmetic projection.
fn length_value(input: &Value, remaining: &mut usize) -> Value {
    let mut size = Value::atom(Ty::U32, len(input));
    if *remaining == 0 {
        return size;
    }
    *remaining -= 1;
    if let Term::Collection(op, args, _) = &*input.term {
        let one = || Value::constant(Ty::U32, "1");
        let (symbol, lhs, rhs) = match op.as_str() {
            "map_del" | "vec_del" | "bytes_del" | "vec_pop_front" | "vec_pop_back"
            | "bytes_pop" => ("-", length_value(&args[0], remaining), one()),
            "vec_push_front" | "vec_push_back" | "bytes_push" | "bytes_insert" | "vec_insert" => {
                ("+", length_value(&args[0], remaining), one())
            }
            "bytes_slice" | "vec_slice" => ("-", args[2].clone(), args[1].clone()),
            "bytes_append" | "vec_append" => (
                "+",
                length_value(&args[0], remaining),
                length_value(&args[1], remaining),
            ),
            "bytes_put" | "vec_put" | "map_keys" | "map_values" | "bytes_to_string"
            | "string_to_bytes" => return length_value(&args[0], remaining),
            _ => return size,
        };
        size.term = Rc::new(Term::Binary(symbol.into(), lhs, rhs));
    }
    size
}

fn at(input: &Value, key: &Value, ty: &Ty) -> Value {
    let mut remaining = VISITS;
    item_at(input, key, ty, &mut remaining)
}

fn item_at(input: &Value, key: &Value, ty: &Ty, remaining: &mut usize) -> Value {
    let unknown = || {
        Value::atom(
            ty.clone(),
            function(
                &format!("item_{:?}_{ty:?}", input.ty),
                &[input.clone(), key.clone()],
            ),
        )
    };
    if *remaining == 0 {
        return unknown();
    }
    *remaining -= 1;
    let mut at = |v: &Value, k: &Value, t: &Ty| item_at(v, k, t, remaining);
    if let Term::Choice(test, yes, no) = &*input.term {
        return Value::choose(test, &at(yes, key, ty), &at(no, key, ty));
    }
    if let Term::Bytes(data) = input.term.as_ref() {
        if let Some(byte) = key
            .raw
            .simplify()
            .as_u64()
            .and_then(|i| data.get(i as usize))
        {
            return Value::constant(Ty::U32, &byte.to_string());
        }
    }
    if let Term::Collection(op, parts, _) = input.term.as_ref() {
        match &**op {
            "map_put" | "vec_put" | "bytes_put" if parts[2].ty == *ty => {
                return Value::choose(&key.eq(&parts[1]), &parts[2], &at(&parts[0], key, ty))
            }
            "vec_push_back" | "bytes_push" if parts[1].ty == *ty => {
                return Value::choose(
                    &key.raw.eq(len(&parts[0])),
                    &parts[1],
                    &at(&parts[0], key, ty),
                )
            }
            "map_del" | "vec_pop_back" | "bytes_pop" => return at(&parts[0], key, ty),
            "vec_pop_front" => {
                return at(&parts[0], &Value::atom(Ty::U32, &key.raw + 1), ty);
            }
            "vec_push_front" if parts[1].ty == *ty => {
                let other = at(&parts[0], &Value::atom(Ty::U32, &key.raw - 1), ty);
                return Value::choose(&key.raw.eq(0), &parts[1], &other);
            }
            "vec_del" | "bytes_del" => {
                let index = key.raw.lt(&parts[1].raw).ite(&key.raw, &(&key.raw + 1));
                return at(&parts[0], &Value::atom(Ty::U32, index), ty);
            }
            "vec_insert" | "bytes_insert" if parts[2].ty == *ty => {
                let index = key.raw.lt(&parts[1].raw).ite(&key.raw, &(&key.raw - 1));
                let old = at(&parts[0], &Value::atom(Ty::U32, index), ty);
                return Value::choose(&key.eq(&parts[1]), &parts[2], &old);
            }
            "vec_slice" | "bytes_slice" => {
                return at(
                    &parts[0],
                    &Value::atom(Ty::U32, &key.raw + &parts[1].raw),
                    ty,
                );
            }
            "bytes_copy" => {
                let offset = &key.raw - &parts[1].raw;
                let in_window = all(&[offset.ge(0), offset.lt(len(&parts[2]))]);
                let original = Value::choose(
                    &key.raw.lt(len(&parts[0])),
                    &at(&parts[0], key, ty),
                    &Value::constant(Ty::U32, "0"),
                );
                return Value::choose(
                    &in_window,
                    &at(&parts[2], &Value::atom(Ty::U32, offset), ty),
                    &original,
                );
            }
            "vec_append" | "bytes_append" => {
                let split = len(&parts[0]);
                let test = key.raw.lt(&split);
                // An unresolved index uses the shared observer. Traversing both
                // halves of a repeatedly doubled collection would be exponential.
                match test.simplify().as_bool() {
                    Some(true) => return at(&parts[0], key, ty),
                    Some(false) => {
                        return at(&parts[1], &Value::atom(Ty::U32, &key.raw - split), ty)
                    }
                    None => {}
                }
            }
            "vec_literal" if parts.iter().all(|item| &item.ty == ty) => {
                // The bounds check excludes every index of an empty literal.
                // Keep the fallback correctly typed even on that path.
                let mut v = Value::atom(ty.clone(), Int::from(0));
                for (i, item) in parts.iter().enumerate() {
                    v = Value::choose(&key.raw.eq(i as i64), item, &v)
                }
                return v;
            }
            _ => {}
        }
    }
    unknown()
}

fn contains(map: &Value, key: &Value) -> Bool {
    let mut remaining = VISITS;
    membership(map, key, &mut remaining)
}

fn membership(map: &Value, key: &Value, remaining: &mut usize) -> Bool {
    let unknown = || {
        all(&[
            len(map).gt(0),
            function(
                &format!("contains_{:?}", map.ty),
                &[map.clone(), key.clone()],
            )
            .ne(0),
        ])
    };
    if *remaining == 0 {
        return unknown();
    }
    *remaining -= 1;
    let mut contains = |m: &Value, k: &Value| membership(m, k, remaining);
    match map.term.as_ref() {
        Term::Choice(test, yes, no) => test.ite(&contains(yes, key), &contains(no, key)),
        Term::Collection(op, _, _) if op == "map_new" => boolean(false),
        Term::Collection(op, parts, _) if op == "map_put" => {
            any(&[key.eq(&parts[1]), contains(&parts[0], key)])
        }
        Term::Collection(op, parts, _) if op == "map_del" => {
            all(&[key.eq(&parts[1]).not(), contains(&parts[0], key)])
        }
        _ => unknown(),
    }
}

impl Execution<'_> {
    pub(super) fn bytes_cast(&mut self, v: &Value, out: &Value, live: &Bool) {
        if let Ty::BytesN(n) = out.ty {
            self.guard(live, len(v).eq(n as i64));
        }
        if matches!(out.ty, Ty::Bytes) {
            self.domain.push(len(out).eq(len(v)));
        }
    }

    pub(super) fn collection(&mut self, id: &str, args: &[Value], ty: &Ty, live: &Bool) -> Value {
        if matches!(id, "bytes_put" | "bytes_insert" | "bytes_push") {
            self.guard(live, args.last().unwrap().raw.le(255));
        }
        if id.ends_with("_len") {
            // A derived length may be out of range on a path that traps.
            // Assuming it is a valid u32 would hide that failure.
            return length_value(&args[0], &mut 512);
        }
        if let (
            "map_key_by_pos" | "map_val_by_pos",
            [map @ Value {
                ty: Ty::Map(key_ty, value_ty),
                ..
            }, index],
        ) = (id, args)
        {
            let valid = index.raw.lt(len(map));
            self.guard(live, valid.clone());
            // Fallible iteration observes raw Val tags before conversion.
            // A heterogeneous map can have keys outside its Rust key type.
            if *ty == Ty::Val {
                return self.input(ty, function(&format!("raw_{id}_{:?}", map.ty), args));
            }
            let key = self.input(key_ty, function(&format!("position_{:?}", map.ty), args));
            self.domain
                .push(all(&[live.clone(), valid]).implies(contains(map, &key)));
            if id == "map_key_by_pos" {
                return key;
            }
            return self.input(value_ty, at(map, &key, value_ty).raw);
        }
        if id == "map_has" {
            return Value::boolean(contains(&args[0], &args[1]));
        }
        if matches!(id, "vec_front" | "vec_back" | "bytes_front" | "bytes_back") {
            let n = len(&args[0]);
            self.guard(live, n.gt(0));
            let index = if id.ends_with("front") {
                Int::from(0)
            } else {
                n - 1
            };
            let item = at(&args[0], &Value::atom(Ty::U32, index), ty);
            return self.input(ty, item.raw);
        }
        if matches!(id, "vec_get" | "map_get" | "bytes_get") {
            let valid = if id == "map_get" {
                contains(&args[0], &args[1])
            } else {
                args[1].raw.lt(len(&args[0]))
            };
            self.guard(live, valid);
            let value = at(&args[0], &args[1], ty);
            if id == "bytes_get" {
                self.domain
                    .push(all(&[live.clone(), all(&self.guards)]).implies(value.raw.le(255)));
            }
            if let Some(bounds) = math::range(&value) {
                self.domain.push(live.implies(bounds))
            }
            return value;
        }
        if let Some(Term::Wrapped(address)) = args.first().map(|a| &*a.term) {
            if address.ty == Ty::Address {
                if id == "get_address_from_muxed_address" {
                    return address.clone();
                }
                if id == "get_id_from_muxed_address" {
                    return Value::constant(ty.clone(), "0");
                }
            }
        }
        let label = format!(
            "host_{id}_{ty:?}_{:?}",
            args.iter().map(|v| &v.ty).collect::<Vec<_>>()
        );
        let mut value = self.input(ty, function(&label, args));
        let size = match id {
            "string_to_bytes" | "bytes_to_string" => len(&args[0]),
            "vec_new" | "map_new" | "bytes_new" => Int::from(0),
            "vec_literal" => Int::from(args.len() as i64),
            "map_put" | "map_del" => {
                let has = contains(&args[0], &args[1]);
                let old = len(&args[0]);
                if id == "map_put" {
                    has.ite(&old, &(&old + 1))
                } else {
                    self.guard(live, has);
                    old - 1
                }
            }
            "vec_put" | "bytes_put" => {
                let n = len(&args[0]);
                self.guard(live, args[1].raw.lt(&n));
                n
            }
            "vec_del" | "bytes_del" => {
                let n = len(&args[0]);
                self.guard(live, args[1].raw.lt(&n));
                n - 1
            }
            "vec_insert" | "bytes_insert" => {
                let n = len(&args[0]);
                self.guard(live, args[1].raw.le(&n));
                n + 1
            }
            "map_keys" | "map_values" => len(&args[0]),
            "vec_push_front" | "vec_push_back" | "bytes_push" => len(&args[0]) + 1,
            "vec_pop_back" | "vec_pop_front" | "bytes_pop" => len(&args[0]) - 1,
            "bytes_copy" => {
                let n = len(&args[0]);
                let end = &args[1].raw + len(&args[2]);
                end.gt(&n).ite(&end, &n)
            }
            "vec_append" | "bytes_append" => len(&args[0]) + len(&args[1]),
            "vec_slice" | "bytes_slice" => {
                self.guard(live, args[2].raw.le(len(&args[0])));
                &args[2].raw - &args[1].raw
            }
            _ => return value,
        };
        self.guard(live, all(&[size.ge(0), size.le(u32::MAX as i64)]));
        self.domain
            .push(all(&[live.clone(), all(&self.guards)]).implies(len(&value).eq(&size)));
        value.term = Rc::new(Term::Collection(id.to_owned(), args.to_vec(), size));
        value
    }

    pub(super) fn literal_size(&mut self, v: &Value, n: usize) {
        self.domain.push(len(v).eq(n as i64));
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/collections.rs"]
mod collection_tests;
