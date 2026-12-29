//! A known finite map has exactly one key at each live position. Count
//! distinct present keys below each candidate. Compare mathematical
//! integers, including signed ones, never tagged Soroban word patterns.
//! Unknown roots, heterogeneous keys, and large histories retain the
//! general map observer. The exact construction introduces no axioms.
use super::*;

const MAX_KEYS: usize = 16;
const MAX_VISITS: usize = 64;

fn history<'a>(map: &'a Value, t: &Ty, keys: &mut Vec<&'a Value>, fuel: &mut usize) -> Option<()> {
    *fuel = fuel.checked_sub(1)?;
    match &*map.term {
        Term::Choice(_, yes, no) => {
            history(yes, t, keys, fuel)?;
            history(no, t, keys, fuel)
        }
        Term::Collection(op, _, _) if op == "map_new" => Some(()),
        Term::Collection(op, args, _)
            if matches!(op.as_str(), "map_put" | "map_del") && args[1].ty == *t =>
        {
            if op == "map_put" && !keys.iter().any(|k| k.raw == args[1].raw) {
                if keys.len() >= MAX_KEYS {
                    return None;
                }
                keys.push(&args[1]);
            }
            history(&args[0], t, keys, fuel)
        }
        _ => None,
    }
}

// Re-encoding a successfully decoded key of one of these types
// preserves the entire Soroban key. Do not extend this to decoders
// that may discard fields or normalize different wire values.
pub(super) fn canonical(ty: &Ty) -> bool {
    ty.primitive()
        || matches!(ty, Ty::Tuple(fields) if fields.iter().all(canonical))
        || matches!(ty, Ty::Array(item, _) if canonical(item))
        || matches!(
            ty,
            Ty::Bool
                | Ty::Char
                | Ty::U256
                | Ty::I256
                | Ty::Duration
                | Ty::Timepoint
                | Ty::Address
                | Ty::Symbol
                | Ty::String
                | Ty::Bytes
                | Ty::BytesN(_)
        )
}

pub(super) fn ordered(map: &Value, index: &Value, t: &Ty) -> Option<Value> {
    if !(t.primitive()
        || matches!(
            t,
            Ty::Bool | Ty::Char | Ty::U256 | Ty::I256 | Ty::Duration | Ty::Timepoint
        ))
    {
        return None;
    }
    let mut keys = Vec::new();
    let mut fuel = MAX_VISITS;
    history(map, t, &mut keys, &mut fuel)?;
    // Even syntactically distinct keys may compare equal at run time.
    let live = keys
        .iter()
        .enumerate()
        .map(|(i, key)| {
            let mut tests = vec![contains(map, key)];
            tests.extend(keys[..i].iter().map(|prior| prior.eq(key).not()));
            all(&tests)
        })
        .collect::<Vec<_>>();
    let mut answer = keys.first()?.raw.clone();
    let zero = Int::from(0);
    let one = Int::from(1);
    for (key, exists) in keys.iter().zip(&live) {
        let mut rank = zero.clone();
        for (other, seen) in keys.iter().zip(&live) {
            let before = all(&[seen.clone(), other.raw.lt(&key.raw)]);
            rank += before.ite(&one, &zero);
        }
        let selected = all(&[exists.clone(), index.raw.eq(&rank)]);
        answer = selected.ite(&key.raw, &answer);
    }
    Some(Value::atom(t.clone(), answer.simplify()))
}
