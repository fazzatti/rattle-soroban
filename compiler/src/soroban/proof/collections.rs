//! Persistent values have no interior mutation. Resolve reads through the
//! updates that built a value, and use a shared function for unknown inputs.
//! Never assume anything about an element outside a vector's live range.
mod rank;
use super::*;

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
    length_of(v, remaining, &mut Default::default())
}

// Shared nodes occur on both sides of a conditional update. Memoize
// successful observations within a single read only. All of the original
// values remain live, so an Rc address identifies the exact same term.
fn length_of(
    v: &Value,
    remaining: &mut usize,
    seen: &mut std::collections::HashMap<*const Term, Int>,
) -> Int {
    if let Term::Choice(test, yes, no) = &*v.term {
        let id = Rc::as_ptr(&v.term);
        if let Some(n) = seen.get(&id) {
            return n.clone();
        }
        if *remaining > 0 {
            *remaining -= 1;
            let length = test.ite(
                &length_of(yes, remaining, seen),
                &length_of(no, remaining, seen),
            );
            seen.insert(id, length.clone());
            return length;
        }
    }
    if let Term::Symbol(length) = &*v.term {
        return length.raw.clone();
    }
    if let Term::Collection(_, _, size) = &*v.term {
        return size.clone();
    }
    if let Term::FixedBytes(n) = &*v.term {
        return Int::from(*n as i64);
    }
    if let Term::Bytes(data) = &*v.term {
        return Int::from(data.len() as i64);
    }
    if let Ty::BytesN(n) = v.ty {
        return Int::from(n as i64);
    }
    function(
        &format!("length_{:?}", carrier(&v.ty)),
        std::slice::from_ref(v),
    )
}

// Both fixed byte wrappers retain the original host object. A checked
// BytesBuffer capacity is a bound, never its actual length.
fn carrier(ty: &Ty) -> &Ty {
    match ty {
        Ty::BytesN(_) | Ty::BytesBuffer(_) => &Ty::Bytes,
        other => other,
    }
}

// replace() omits the prefix or suffix when its endpoints coincide.
// Expand the full arithmetic only for that exact conditional append.
// No condition or branch in the SMT observation is replaced.
fn skips_empty_slice(test: &Bool, kept: &Value, full: &Value) -> bool {
    let Term::Collection(op, parts, _) = &*full.term else {
        return false;
    };
    if !matches!(op.as_str(), "bytes_append" | "vec_append") || !index_test(test, &mut 24) {
        return false;
    }
    let (left, right) = (&parts[0], &parts[1]);
    let (same, extra) = if left.raw == kept.raw {
        (left, right)
    } else {
        (right, left)
    };
    matches!(&*extra.term, Term::Collection(slice, range, _)
        if matches!(slice.as_str(), "bytes_slice" | "vec_slice")
            && same.raw == kept.raw
            && len(same) == len(kept)
            && (test.simplify() == range[1].eq(&range[2]).simplify()
                || test.simplify() == range[2].eq(&range[1]).simplify()))
}

// Preserve the arithmetic behind a size change in the source projection.
// A fresh scalar for each length would make e.g. after + 1 == before
// unprovable even for a single successful pop. Bound expansion on shared
// collection trees just as we bound the arithmetic projection.
pub(super) fn length_value(input: &Value, remaining: &mut usize) -> Value {
    if let Term::Symbol(length) = &*input.term {
        return length.clone();
    }
    let mut size = Value::atom(Ty::U32, len(input));
    if *remaining == 0 {
        return size;
    }
    *remaining -= 1;
    if let Term::Choice(test, yes, no) = &*input.term {
        if skips_empty_slice(test, yes, no) {
            size.term = length_value(no, remaining).term;
        }
    } else if let Term::Collection(op, args, _) = &*input.term {
        if op == "prng_bytes_new" {
            size.term = args[0].term.clone();
            return size;
        }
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
            "bytes_put" | "vec_put" | "map_keys" | "map_values" => {
                return length_value(&args[0], remaining);
            }
            _ => return size,
        };
        size.term = Rc::new(Term::Binary(symbol.into(), lhs, rhs));
    }
    size
}

pub(super) fn at(input: &Value, key: &Value, ty: &Ty) -> Value {
    let mut remaining = VISITS;
    item_at(input, key, ty, &mut remaining)
}

fn item_at(input: &Value, key: &Value, ty: &Ty, remaining: &mut usize) -> Value {
    lookup(input, key, ty, remaining, &mut Default::default())
}

// A single query and all its recursive subqueries ask for the same
// element type. Include the observed index. Slicing can reach the same
// vector with different offsets even inside one observation.
#[derive(Default)]
struct Reads<'a> {
    cache: std::collections::HashMap<(*const Term, Int, Int), Value>,
    // A fallible read sees the actual Val written at a leaf. Never box
    // the result of an unknown typed observation of a lazy collection.
    word: Option<&'a mut dyn FnMut(&Value) -> Value>,
    checked_view: bool,
}

impl Reads<'_> {
    fn item(&mut self, v: &Value) -> Value {
        match &mut self.word {
            Some(word) => word(v),
            None => v.clone(),
        }
    }
}

// Vec<T> and Vec<Val> are views of one host object. Retain the original
// writes, including malformed elements. Conversion happens on access.
pub(super) fn vector_view(input: &Value, ty: &Ty) -> Value {
    Value {
        ty: ty.clone(),
        term: Rc::new(Term::Collection(
            "vec_view".into(),
            vec![input.clone()],
            len(input),
        )),
        ..input.clone()
    }
}

// MapTryIter checks each coordinate, then projects the stored pair of
// words as (K, V). Only recover an exact inverse, never reinterpret the
// semantic ID of a Val as the mathematical value of a different type.
pub(super) fn checked_pair(payload: &Value, ty: &Ty) -> Option<Vec<Value>> {
    let (Ty::Tuple(words), Term::Record(fields), Ty::Tuple(types)) =
        (&payload.ty, &*payload.term, ty)
    else {
        return None;
    };
    if words.as_slice() != [Ty::Val, Ty::Val] || types.len() != 2 || fields.len() != 2 {
        return None;
    }
    fields
        .iter()
        .zip(types)
        .map(|((_, word), target)| {
            if word.ty != Ty::Val {
                return None;
            }
            let mut item = match (&*word.term, target) {
                (_, Ty::Val) => word.clone(),
                (Term::Wrapped(item), target) if &item.ty == target => item.clone(),
                _ => return None,
            };
            item.local_bits = None;
            Some(item)
        })
        .collect()
}

fn lookup(input: &Value, key: &Value, ty: &Ty, remaining: &mut usize, seen: &mut Reads) -> Value {
    let id = (Rc::as_ptr(&input.term), input.raw.clone(), key.raw.clone());
    if let Some(v) = seen.cache.get(&id) {
        return v.clone();
    }
    let v = resolve(input, key, ty, remaining, seen);
    seen.cache.insert(id, v.clone());
    v
}

// Inspect only the arithmetic close to an index. If it depends on a
// long history of writes, preserve the symbolic select instead of
// simplifying that entire history at every point in the same read.
fn index_test<T: Ast>(node: &T, fuel: &mut usize) -> bool {
    if *fuel == 0 {
        return false;
    }
    *fuel -= 1;
    (0..node.num_children()).all(|i| index_test(&node.nth_child(i).unwrap(), fuel))
}

fn compare(test: &Bool) -> Option<bool> {
    if index_test(test, &mut 24) {
        test.simplify().as_bool()
    } else {
        test.as_bool()
    }
}

fn observe(test: &Bool, yes: &Value, no: &Value) -> Value {
    Value::select(test, compare(test), yes, no)
}

fn resolve(input: &Value, key: &Value, ty: &Ty, remaining: &mut usize, seen: &mut Reads) -> Value {
    let unknown_as = |ty: &Ty| {
        let carrier = carrier(&input.ty);
        Value::atom(
            ty.clone(),
            function(
                &format!("item_{carrier:?}_{ty:?}"),
                &[input.clone(), key.clone()],
            ),
        )
    };
    let unknown = || unknown_as(ty);
    if *remaining == 0 {
        // A bounded walk may have stopped before crossing a lazy view.
        seen.checked_view |= matches!(input.ty, Ty::Vec(_) | Ty::Map(..));
        return unknown();
    }
    *remaining -= 1;
    let raw = seen.word.is_some();
    let mut at = |v: &Value, k: &Value, t: &Ty| lookup(v, k, t, remaining, seen);
    if let Term::Choice(test, yes, no) = &*input.term {
        // An observation keeps the exact guard. Branches have already
        // been inspected when the collection was constructed.
        return Value::select(test, test.as_bool(), &at(yes, key, ty), &at(no, key, ty));
    }
    if let Term::Bytes(data) = input.term.as_ref() {
        let index = key.raw.simplify();
        if let Some(i) = index.as_u64() {
            if let Some(byte) = data.get(i as usize) {
                return Value::constant(Ty::U32, &byte.to_string());
            }
        } else if !data.is_empty() && data.len() <= VISITS {
            // A symbolic window can leave a suffix at a symbolic offset.
            // Represent a short literal by its runs and keep observations
            // outside the original buffer unconstrained.
            let mut byte = Int::from(data[0] as i64);
            for (i, pair) in data.windows(2).enumerate() {
                if pair[0] != pair[1] {
                    byte = index.gt(i as i64).ite(&Int::from(pair[1] as i64), &byte);
                }
            }
            let inside = all(&[index.ge(0), index.lt(data.len() as i64)]);
            return Value::atom(Ty::U32, inside.ite(&byte, &unknown().raw));
        }
    }
    if let Term::Collection(op, parts, _) = input.term.as_ref() {
        // The initial policy map is empty. Each transition must
        // separately prove that the next map preserves typed reads.
        // Apply this invariant only to a recognized policy map.
        if let ("policy_input", Ty::Map(_, value)) = (op.as_str(), &input.ty) {
            return seen.item(&unknown_as(value));
        }
        match &**op {
            // The host constructs this list from delegated addresses.
            // A normal Vec<Address> argument has no such guarantee.
            "get_delegated_signers_for_current_auth_check" => {
                return seen.item(&unknown_as(&Ty::Address));
            }
            "serialize_to_bytes" => return xdr::scalar(&parts[0]).unwrap().byte(key),
            "little_endian" => return bits::byte(&parts[0], key),
            "u256_val_to_be_bytes" | "i256_val_to_be_bytes"
                if matches!(parts[0].ty, Ty::U256 | Ty::I256) =>
            {
                return words::byte(&parts[0], key)
            }
            "vec_view" => {
                if *ty == Ty::Val {
                    return at(&parts[0], key, ty);
                }
                seen.checked_view = true;
                return unknown();
            }
            "map_put" | "vec_put" | "bytes_put" if raw || parts[2].ty == *ty => {
                // Equality with the very same semantic key is reflexive
                // even when the expression is too large for index_test.
                // Keep the winning payload's type for a checked read.
                if key.ty == parts[1].ty && key.raw == parts[1].raw {
                    return seen.item(&parts[2]);
                }
                let other = at(&parts[0], key, ty);
                return observe(&key.eq(&parts[1]), &seen.item(&parts[2]), &other);
            }
            "vec_push_back" | "bytes_push" if raw || parts[1].ty == *ty => {
                let other = at(&parts[0], key, ty);
                return observe(&key.raw.eq(len(&parts[0])), &seen.item(&parts[1]), &other);
            }
            "map_del" | "vec_pop_back" | "bytes_pop" => return at(&parts[0], key, ty),
            "vec_pop_front" => {
                return at(&parts[0], &Value::atom(Ty::U32, &key.raw + 1), ty);
            }
            "vec_push_front" if raw || parts[1].ty == *ty => {
                let other = at(&parts[0], &Value::atom(Ty::U32, &key.raw - 1), ty);
                return observe(&key.raw.eq(0), &seen.item(&parts[1]), &other);
            }
            "vec_del" | "bytes_del" => {
                let index = key.raw.lt(&parts[1].raw).ite(&key.raw, &(&key.raw + 1));
                return at(&parts[0], &Value::atom(Ty::U32, index), ty);
            }
            "vec_insert" | "bytes_insert" if raw || parts[2].ty == *ty => {
                let index = key.raw.lt(&parts[1].raw).ite(&key.raw, &(&key.raw - 1));
                let old = at(&parts[0], &Value::atom(Ty::U32, index), ty);
                return observe(&key.eq(&parts[1]), &seen.item(&parts[2]), &old);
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
                let original = observe(
                    &key.raw.lt(len(&parts[0])),
                    &at(&parts[0], key, ty),
                    &Value::constant(Ty::U32, "0"),
                );
                return observe(
                    &in_window,
                    &at(&parts[2], &Value::atom(Ty::U32, offset), ty),
                    &original,
                );
            }
            "vec_append" | "bytes_append" => {
                let split = len(&parts[0]);
                let test = key.raw.lt(&split);
                // The split point of a reassembled slice can be symbolic.
                // Resolve both offsets under complementary guards. Both
                // traversals draw from the same per-observation budget.
                match test.simplify().as_bool() {
                    Some(true) => return at(&parts[0], key, ty),
                    Some(false) => {
                        return at(&parts[1], &Value::atom(Ty::U32, &key.raw - split), ty)
                    }
                    None => {
                        return Value::select(
                            &test,
                            None,
                            &at(&parts[0], key, ty),
                            &at(&parts[1], &Value::atom(Ty::U32, &key.raw - split), ty),
                        )
                    }
                }
            }
            "vec_literal" | "bytes_literal" if raw || parts.iter().all(|item| &item.ty == ty) => {
                // The bounds check excludes every index of an empty literal.
                // Keep the fallback correctly typed even on that path.
                let mut v = Value::atom(ty.clone(), Int::from(0));
                // Normalize an index once, independently of the number
                // of elements and the size of earlier writes.
                if let Some(index) = index_test(&key.raw, &mut 24)
                    .then(|| key.raw.simplify().as_u64())
                    .flatten()
                {
                    return parts.get(index as usize).map_or(v, |item| seen.item(item));
                }
                for (i, item) in parts.iter().enumerate() {
                    v = Value::select(&key.raw.eq(i as i64), None, &seen.item(item), &v)
                }
                return v;
            }
            // A successful lookup never reaches an empty collection.
            "map_new" | "vec_new" => return unknown(),
            _ => {}
        }
    }
    // The outer Vec or Map tag does not validate the type of each
    // element. Resolve the very same wire word observed by try_get, even
    // for an input that has never been explicitly cast from Vec<Val>.
    seen.checked_view |= matches!(input.ty, Ty::Vec(_) | Ty::Map(..));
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
    // Reuse the same index arithmetic and conditional guards for direct
    // reads and for try_get / try_iter. Unknown inputs and retyped views
    // need a checked conversion only after selecting the requested word.
    fn observed_item(&mut self, input: &Value, key: &Value, ty: &Ty, live: &Bool) -> Value {
        // Checked SDK byte reads return Option<u8>. The host stores a
        // U32Val, also read by unchecked access and iteration. Project the
        // same word after resolving writes and keep the caller's bounds test.
        if *ty == Ty::U8 && matches!(input.ty, Ty::Bytes | Ty::BytesN(_)) {
            let word = self.observed_item(input, key, &Ty::U32, live);
            return math::truncate(ty, &word.raw);
        }
        if *ty != Ty::Val {
            let mut reads = Reads::default();
            let mut remaining = VISITS;
            let value = lookup(input, key, ty, &mut remaining, &mut reads);
            if !reads.checked_view {
                return value;
            }
        }
        let mut remaining = VISITS;
        let mut project = |item: &Value| {
            let mut word = self.convert(item, &Ty::Val, live, false);
            // A host projection may assign a new relative handle.
            word.local_bits = None;
            word
        };
        let mut reads = Reads {
            word: Some(&mut project),
            ..Reads::default()
        };
        let word = lookup(input, key, &Ty::Val, &mut remaining, &mut reads);
        if *ty == Ty::Val {
            return word;
        }
        self.checked_word(&word, ty, live)
    }

    fn checked_word(&mut self, word: &Value, ty: &Ty, live: &Bool) -> Value {
        // The optional getter uses None only outside the live range.
        // Within it, a failed checked decode traps just like get_unchecked.
        let bounds = self.trial.take();
        let active = bounds
            .as_ref()
            .map_or_else(|| live.clone(), |tests| all(&[live.clone(), all(tests)]));
        let value = self.convert(word, ty, &active, false);
        self.trial = bounds;
        value
    }

    // This key is arbitrary. Prove that a value retained across the
    // policy back edge can always be read with the stated SDK type.
    pub(super) fn policy_value(&mut self, map: &Value, key: &Value, ty: &Ty, live: &Bool) {
        let active = all(&[live.clone(), contains(map, key)]);
        let word = self.observed_item(map, key, &Ty::Val, &active);
        self.trial = Some(vec![]);
        self.convert(&word, ty, &active, false);
        let valid = all(&self.trial.take().unwrap());
        self.obligations.push(Obligation {
            origin: Origin::Group("ensures"),
            label: "policy map must retain decodable values".into(),
            holds: active.implies(valid),
        });
    }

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
                ty: Ty::Map(key_ty, _),
                ..
            }, index],
        ) = (id, args)
        {
            let valid = index.raw.lt(len(map));
            self.guard(live, valid.clone());
            // Fallible iteration observes raw Val tags before conversion.
            // A heterogeneous map can have keys outside its Rust key type.
            if let Some(key) = rank::ordered(map, index, key_ty) {
                if id == "map_key_by_pos" {
                    return if *ty == Ty::Val {
                        self.convert(&key, ty, live, false)
                    } else {
                        key
                    };
                }
                return self.observed_item(map, &key, ty, live);
            }
            let word = self.input(&Ty::Val, function(&format!("raw_{id}_{:?}", map.ty), args));
            if *ty == Ty::Val {
                return word;
            }
            let decoded = self.checked_word(&word, ty, live);
            if id == "map_key_by_pos" && ty == key_ty.as_ref() && rank::canonical(ty) {
                // Bounds do not guarantee a successful conversion. In a
                // specification the tag check is a separate obligation, so
                // include it explicitly even when there is no body guard.
                let reached = all(&[
                    live.clone(),
                    valid,
                    all(&self.guards),
                    self.has_wire_tag(&word, ty),
                ]);
                // Soroban keys are unique. A key at a live position
                // selects exactly the raw value at that position. Reading
                // this value as a typed item still needs its own check.
                let position = function(
                    &format!("map_position_{:?}", map.ty),
                    &[map.clone(), decoded.clone()],
                );
                let by_key = self.observed_item(map, &decoded, &Ty::Val, &reached);
                let by_index = function(&format!("raw_map_val_by_pos_{:?}", map.ty), args);
                self.domain.push(reached.implies(all(&[
                    contains(map, &decoded),
                    position.eq(&index.raw),
                    by_index.eq(&by_key.raw),
                ])));
            }
            return decoded;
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
            let item = self.observed_item(&args[0], &Value::atom(Ty::U32, index), ty, live);
            if *ty == Ty::Val {
                return item;
            }
            return self.input(ty, item.raw);
        }
        if matches!(id, "vec_get" | "map_get" | "bytes_get") {
            let valid = if id == "map_get" {
                contains(&args[0], &args[1])
            } else {
                args[1].raw.lt(len(&args[0]))
            };
            self.guard(live, valid);
            let value = self.observed_item(&args[0], &args[1], ty, live);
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
        if matches!(id, "bytes_to_string" | "string_to_bytes") {
            // Both host imports copy the octets verbatim. The semantic
            // identity follows the contents. The target type still decides
            // the ledger tag, and a new object can have a different handle.
            let mut copy = Value::atom(ty.clone(), args[0].raw.clone());
            self.domain.push(live.implies(len(&copy).eq(len(&args[0]))));
            copy.term = args[0].term.clone();
            return copy;
        }
        let label = format!(
            "host_{id}_{ty:?}_{:?}",
            args.iter().map(|v| &v.ty).collect::<Vec<_>>()
        );
        let mut value = self.input(ty, function(&label, args));
        let size = match id {
            "serialize_to_bytes" => match xdr::scalar(&args[0]) {
                Some(item) => item.len(),
                None => return value,
            },
            "u256_val_to_be_bytes" | "i256_val_to_be_bytes" => Int::from(32),
            "vec_new" | "map_new" | "bytes_new" => Int::from(0),
            "vec_literal" | "bytes_literal" => Int::from(args.len() as i64),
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
            "get_delegated_signers_for_current_auth_check" => len(&value),
            "vec_push_front" | "vec_push_back" | "bytes_push" => len(&args[0]) + 1,
            "vec_pop_back" | "vec_pop_front" | "bytes_pop" => len(&args[0]) - 1,
            "bytes_copy" => {
                let n = len(&args[0]);
                let end = &args[1].raw + len(&args[2]);
                end.gt(&n).ite(&end, &n)
            }
            "vec_append" | "bytes_append" => len(&args[0]) + len(&args[1]),
            "vec_slice" | "bytes_slice" => {
                let length = len(&args[0]);
                self.guard(live, args[2].raw.le(&length));
                // A whole slice has the original ledger contents. Its
                // temporary host handle can still be different.
                if args[1].raw.simplify().as_i64() == Some(0)
                    && args[2].raw.simplify() == length.simplify()
                {
                    // Keep one content term in both proof passes. The
                    // source projector does not consume domain lemmas.
                    value.raw = args[0].raw.clone();
                }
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
