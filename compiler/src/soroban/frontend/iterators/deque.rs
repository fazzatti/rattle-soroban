//! A deque range evaluates both bounds once. Its positions stay relative
//! to the original logical order even if the physical range wraps.
//! A BinaryHeap drain visits every item once in underlying heap order.
use super::*;
use slices::{calc, require};

pub(super) fn source(scope: &Scope<'_>, m: &MethodCall) -> bool {
    (m.method == "drain" && scope.priority_slot(&m.receiver).is_some())
        || (matches!(
            m.method.to_string().as_str(),
            "range" | "range_mut" | "drain"
        ) && scope.deque_slot(&m.receiver).is_some())
}

impl Traversal {
    pub(super) fn deque(
        scope: &mut Scope<'_>,
        m: &MethodCall,
        limit: Option<u32>,
        backwards: bool,
    ) -> Res<Self> {
        if m.turbofish.is_some() {
            return Err("a VecDeque range takes one Rust range value".into());
        }
        let priority = scope.priority_slot(&m.receiver);
        let slot = priority
            .or_else(|| scope.deque_slot(&m.receiver))
            .expect("typed sequence source");
        scope.available(slot)?;
        let mutable = m.method == "range_mut";
        let owned = m.method == "drain";
        let mut init = vec![];
        let (base, start, end) = if owned {
            let v = if priority.is_some() {
                scope.drain_priority(slot, m)?
            } else {
                scope.drain_deque(slot, m)?
            };
            let data = scope.save(v, &mut init);
            let length = scope.save(arrays::len(&data), &mut init);
            (data, number(0), length)
        } else {
            count(&m.method.to_string(), m.args.len(), 1)?;
            if mutable {
                scope.writable(&m.receiver)?;
            }
            let E::Range(range) = borrows::strip(&m.args[0]) else {
                return Err("VecDeque iteration needs a Rust range".into());
            };
            let base = scope.save(scope.get(slot), &mut init);
            let bounds = scope.sequence_range(range, &base, &mut init)?;
            require(&mut init, bounds.valid);
            (base, scope.get(bounds.start), scope.get(bounds.end))
        };
        let length = scope.save(calc("-", end.clone(), start.clone()), &mut init);
        let index = Local::new(scope, number(0), &mut init);
        let mut body = vec![];
        let offset = if backwards {
            calc("-", calc("-", end, index.get()), number(1))
        } else {
            calc("+", start, index.get())
        };
        let pos = scope.save(offset, &mut body);
        let place = mutable.then(|| borrows::Place::element(slot, pos.clone()));
        Ok(Self {
            init,
            test: predicate("<", index.get(), length.clone()),
            body,
            advance: index.change("+"),
            size: Some(Size::Exact(length)),
            limit,
            item: Some(arrays::item(base, pos)),
            place,
            depth: usize::from(!owned),
        })
    }
}
