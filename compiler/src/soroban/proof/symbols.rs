//! A symbol's abstract identity is its sequence of nonzero six-bit
//! digits. It fits in the unbounded SMT integer for the full 32 bytes.
//! Only the first nine bytes can produce an immediate Wasm value. Longer
//! symbols have transient object handles that are never content IDs.
use super::*;

const REJECTED: i64 = -1;

impl Value {
    pub(super) fn selected_local_bits(cond: &Bool, yes: &Self, no: &Self) -> Option<Int> {
        Some(cond.ite(yes.local_bits.as_ref()?, no.local_bits.as_ref()?))
    }

    // A rejected constructor has its own trap guard. It contributes
    // no width to the source projection of a successful execution.
    // Keep the exact conditional in SMT, including the failing arm.
    pub(super) fn select_symbol(cond: &Bool, yes: &Self, no: &Self) -> Self {
        let mut result = Self::atom(Ty::Symbol, cond.ite(&yes.raw, &no.raw));
        result.local_bits = Self::selected_local_bits(cond, yes, no);
        if let (Term::Symbol(a), Term::Symbol(b)) = (&*yes.term, &*no.term) {
            let mut width = Self::select(cond, None, a, b);
            if yes.raw.as_i64() == Some(REJECTED) {
                width.term = b.term.clone();
            } else if no.raw.as_i64() == Some(REJECTED) {
                width.term = a.term.clone();
            }
            result.term = Rc::new(Term::Symbol(width));
        }
        result
    }
}

impl Execution<'_> {
    fn constructed_symbol(&mut self, id: Int, length: Value, valid: &Bool) -> Value {
        let mut result = Value::atom(Ty::Symbol, id);
        self.domain
            .push(valid.implies(collections::len(&result).eq(&length.raw)));
        result.local_bits = Some(self.constructed_symbol_bits(&result, &length));
        result.term = Rc::new(Term::Symbol(length));
        result
    }

    pub(super) fn known_symbol(&mut self, bytes: &[u8]) -> Option<Value> {
        if bytes.len() > 32 {
            return None;
        }
        let mut number = ethnum::U256::ZERO;
        for b in bytes {
            let digit = match b {
                b'_' => 1,
                b'0'..=b'9' => *b - b'0' + 2,
                b'A'..=b'Z' => *b - b'A' + 12,
                b'a'..=b'z' => *b - b'a' + 38,
                _ => return None,
            };
            number = (number << 6u32) + ethnum::U256::from(digit);
        }
        Some(self.constructed_symbol(
            number.to_string().parse().unwrap(),
            Value::constant(Ty::U32, &bytes.len().to_string()),
            &boolean(true),
        ))
    }

    pub(super) fn text_symbol(&mut self, input: &Value, live: &Bool, short: bool) -> Value {
        let mut size = collections::length_value(input, &mut 512);
        // The two arms of a local Result can share a payload slot.
        // For an unwrapped UTF-8 value, recover a known width only if
        // the success path proves that width. Keep the full conditional
        // length in the executable theorem even when this check succeeds.
        if let Term::Choice(_, yes, _) = &*input.term {
            if let Some(width) = collections::len(yes).simplify().as_u64() {
                let wrong = all(&[
                    all(&self.domain),
                    all(&self.guards),
                    live.clone(),
                    size.raw.ne(width),
                ]);
                if solve::impossible(&wrong).unwrap_or(false) {
                    size.term = Rc::new(Term::Constant(width.to_string()));
                }
            }
        }
        let n = &size.raw;
        let limit = if short { 9 } else { 32 };
        let mut valid = vec![n.ge(0), n.le(limit)];
        let mut number = Int::from(0);
        let end = n.simplify().as_u64().unwrap_or(limit).min(limit);
        for i in 0..end {
            let byte =
                collections::at(input, &Value::constant(Ty::U32, &i.to_string()), &Ty::U32).raw;
            let digit = |lo: u8, hi: u8, first: i64, other: Int| {
                all(&[byte.ge(i64::from(lo)), byte.le(i64::from(hi))])
                    .ite(&(&byte - i64::from(lo) + first), &other)
            };
            let code = digit(
                b'_',
                b'_',
                1,
                digit(
                    b'0',
                    b'9',
                    2,
                    digit(b'A', b'Z', 12, digit(b'a', b'z', 38, Int::from(0))),
                ),
            )
            .simplify();
            let used = n.gt(i);
            valid.push(used.implies(code.ne(0)));
            number = used.ite(&(&number * 64 + code), &number);
        }
        let valid = all(&valid).simplify();
        self.guard(live, valid.clone());
        // A bad leading digit contributes zero, and an overlong name
        // can share its prefix with a legal one. Even a trapping
        // branch participates in joins, including joins of entire records.
        // Keep rejected encodings outside the valid content ID space.
        let id = valid.ite(&number, &Int::from(REJECTED)).simplify();
        self.constructed_symbol(id, size, &all(&[live.clone(), valid]))
    }

    pub(super) fn constructed_symbol_bits(&mut self, symbol: &Value, length: &Value) -> Int {
        let immediate = &symbol.raw * 256 + 14;
        if length.raw.as_u64().is_some_and(|n| n <= 9) {
            return immediate;
        }
        let object = self.fresh(&Ty::U32, "symbol_handle").raw * (1i64 << 32) + 74;
        length.raw.le(9).ite(&immediate, &object)
    }
}
