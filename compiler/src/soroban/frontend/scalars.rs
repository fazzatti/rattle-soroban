//! Keep tuple and private record fields in locals when every write
//! constructs a value here and every other read is a projection.
//! Constructors may supply named fields in any order. Expressions still
//! evaluate left to right, then all fields become visible together.
use super::*;

struct Product {
    parts: Vec<Ty>,
    names: Vec<String>,
    first: u32,
}
impl Product {
    fn slot(&self, field: &str) -> u32 {
        let offset = if self.names.is_empty() {
            field.parse().unwrap()
        } else {
            self.names.iter().position(|n| n == field).unwrap() as u32
        };
        self.first + offset
    }
}
type Slots = BTreeMap<u32, Product>;

pub(super) fn lower(locals: &mut Vec<Ty>, first: usize, code: &mut Code, defs: &Defs) {
    let mut slots: Slots = locals
        .iter()
        .enumerate()
        .skip(first)
        .filter_map(|(i, ty)| match ty {
            Ty::Tuple(parts) => Some((
                i as u32,
                Product {
                    parts: parts.clone(),
                    names: vec![],
                    first: 0,
                },
            )),
            Ty::LocalRecord(_) | Ty::GenericRecord(_) => {
                let (fields, named) = defs.record_fields(ty)?;
                Some((
                    i as u32,
                    Product {
                        parts: fields.iter().map(|(_, ty)| ty.clone()).collect(),
                        names: if named {
                            fields.iter().map(|(n, _)| n.clone()).collect()
                        } else {
                            vec![]
                        },
                        first: 0,
                    },
                ))
            }
            _ => None,
        })
        .collect();
    if slots.is_empty() {
        return;
    }
    let mut copies = BTreeMap::new();
    inspect(code, &mut slots, &mut copies);
    // A copy connects the representation of its two ends, in either
    // direction. Propagate escapes (including ABI inputs) to a fixed point.
    let mut work: Vec<_> = copies
        .keys()
        .filter(|id| !slots.contains_key(id))
        .copied()
        .collect();
    while let Some(id) = work.pop() {
        for other in &copies[&id] {
            if slots.remove(other).is_some() {
                work.push(*other);
            }
        }
    }
    for entry in slots.values_mut() {
        entry.first = locals.len() as u32;
        locals.extend_from_slice(&entry.parts);
    }
    if !slots.is_empty() {
        rewrite(code, &slots);
    }
}

fn inspect(code: &[Step], slots: &mut Slots, copies: &mut BTreeMap<u32, BTreeSet<u32>>) {
    for (i, op) in code.iter().enumerate() {
        match op {
            Step::Get(id) => match code.get(i + 1) {
                Some(Step::Set(other)) => {
                    if slots.contains_key(id) || slots.contains_key(other) {
                        copies.entry(*id).or_default().insert(*other);
                        copies.entry(*other).or_default().insert(*id);
                    }
                }
                Some(Step::Call(Call {
                    op: Op::Field(_), ..
                })) => {}
                _ => {
                    slots.remove(id);
                }
            },
            Step::Set(id)
                if !matches!(
                    i.checked_sub(1).map(|j| &code[j]),
                    Some(Step::Get(_))
                        | Some(Step::Call(Call {
                            op: Op::Pack(_),
                            ..
                        }))
                ) && !matches!(
                    &code[..i],
                    [
                        ..,
                        Step::Get(_),
                        Step::Get(_),
                        Step::Get(_),
                        Step::Get(_),
                        Step::Call(Call {
                            op: Op::CarryProduct(CarryPart::Pair),
                            ..
                        })
                    ]
                ) =>
            {
                slots.remove(id);
            }
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                inspect(a, slots, copies);
                inspect(b, slots, copies);
            }
            Step::Block(body) => inspect(body, slots, copies),
            _ => {}
        }
    }
}

fn rewrite(code: &mut Code, slots: &Slots) {
    let mut input = std::mem::take(code).into_iter().peekable();
    while let Some(mut op) = input.next() {
        match (&mut op, input.peek()) {
            (Step::Get(from), Some(Step::Set(to))) if slots.contains_key(from) => {
                let a = &slots[from];
                let b = &slots[to];
                debug_assert_eq!(a.parts, b.parts);
                for i in 0..a.parts.len() as u32 {
                    code.push(Step::Get(a.first + i));
                    code.push(Step::Set(b.first + i));
                }
                input.next();
                continue;
            }
            (
                Step::Get(id),
                Some(Step::Call(Call {
                    op: Op::Field(k), ..
                })),
            ) if slots.contains_key(id) => {
                op = Step::Get(slots[id].slot(k));
                input.next();
            }
            (
                Step::Call(Call {
                    op: Op::CarryProduct(CarryPart::Pair),
                    args,
                    ..
                }),
                Some(Step::Set(id)),
            ) if slots.contains_key(id) => {
                // Only the four frozen reads can be replayed. The original
                // receiver and arguments (including any effects) are above
                // them in the prefix. Commit both fields after the last read.
                let product = &slots[id];
                let operands = code.len() - 4..code.len();
                let part = |which| {
                    Step::Call(Call {
                        op: Op::CarryProduct(which),
                        args: args.clone(),
                        ret: args[0].clone(),
                    })
                };
                code.push(part(CarryPart::Low));
                code.extend_from_within(operands);
                code.push(part(CarryPart::High));
                code.extend([Step::Set(product.first + 1), Step::Set(product.first)]);
                input.next();
                continue;
            }
            (
                Step::Call(Call {
                    op: Op::Pack(fields),
                    args,
                    ..
                }),
                Some(Step::Set(id)),
            ) if slots.contains_key(id) => {
                let product = &slots[id];
                debug_assert_eq!(args.len(), product.parts.len());
                if fields.is_empty() {
                    code.extend(
                        (product.first..product.first + args.len() as u32)
                            .rev()
                            .map(Step::Set),
                    );
                } else {
                    code.extend(
                        fields
                            .iter()
                            .rev()
                            .map(|name| Step::Set(product.slot(name))),
                    );
                }
                input.next();
                continue;
            }
            (Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _), _) => {
                rewrite(a, slots);
                rewrite(b, slots);
            }
            (Step::Block(body), _) => rewrite(body, slots),
            _ => {}
        }
        code.push(op)
    }
}
