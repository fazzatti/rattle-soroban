//! Rust string iterators. A probe with no match advances a cursor but
//! never runs a downstream callback. Keep the unmatched region separate
//! so a miss in a multibyte substring cannot split a UTF-8 scalar.
use super::*;
use pull::flag;
use slices::{calc, compare, num};
use text::search::Pattern;

pub(super) fn source(m: &MethodCall) -> bool {
    matches!(
        m.method.to_string().as_str(),
        "matches"
            | "rmatches"
            | "match_indices"
            | "rmatch_indices"
            | "split_terminator"
            | "rsplit_terminator"
            | "split_ascii_whitespace"
            | "split_whitespace"
            | "lines"
            | "lines_any"
    )
}

fn both(a: Expr, b: Expr) -> Expr {
    select(a, b, flag(false))
}
fn not(v: Expr) -> Expr {
    compare("==", v, flag(false))
}
fn either(a: Expr, b: Expr) -> Expr {
    select(a, flag(true), b)
}

// A bare final carriage return is data. Only a carriage return
// immediately before a consumed newline belongs to the terminator.
fn line_end(data: &Expr, len: &Expr, lo: &Expr, hi: &Expr) -> Expr {
    let last = calc("-", hi.clone(), num(1));
    let cr = compare("==", text::byte_at(data, last.clone()), num(13));
    let terminated = compare("<", hi.clone(), len.clone());
    let nonempty = compare("<", lo.clone(), hi.clone());
    select(both(terminated, both(nonempty, cr)), last, hi.clone())
}

impl Traversal {
    pub(super) fn fields(
        scope: &mut Scope<'_>,
        m: &MethodCall,
        limit: Option<u32>,
        backwards: bool,
        value: Expr,
        mut init: Code,
    ) -> Res<Self> {
        let id = m.method.to_string();
        let reverse = id.starts_with('r') ^ backwards;
        let lines = id.starts_with("lines");
        let words = id.ends_with("whitespace");
        let indices = id.ends_with("match_indices");
        let matches = indices || id.ends_with("matches");
        let inclusive = id == "split_inclusive";
        let terminate = lines || inclusive || id.ends_with("terminator");
        let counted = id.contains("splitn");
        count(
            &id,
            m.args.len(),
            if lines || words {
                0
            } else {
                1 + usize::from(counted)
            },
        )?;
        if m.turbofish.is_some() {
            return Err(format!("infer the pattern type for str::{id}"));
        }
        let cap = text::capacity(&value)?;
        let data = scope.save(text::data(value)?, &mut init);
        let len = scope.save(arrays::len(&data), &mut init);
        let remaining = if counted {
            let n = scope.expr(&m.args[0], Some(&Ty::U32))?;
            Some(Local::new(scope, n, &mut init))
        } else {
            None
        };
        let pattern = if lines {
            Pattern::Byte(b'\n')
        } else if words {
            Pattern::whitespace(scope, id == "split_ascii_whitespace")
        } else {
            Pattern::new(scope, m.args.last().unwrap(), &mut init)?
        };
        if backwards && !pattern.double_ended() {
            return Err(format!("str::{id} cannot reverse a substring search iterator; choose the explicit search direction"));
        }
        // Only probes without callbacks can be omitted. Empty needles
        // also match the terminal boundary. Neither those nor a shorter
        // explicit loop limit may be bypassed by an early miss.
        let width = match &pattern {
            Pattern::Byte(_) => 1,
            Pattern::Literal(s) => s.len() as u32,
            _ => 0,
        };
        let size = if limit.is_none() && (words || width != 0) {
            let bound = if words {
                // Nonempty words need a byte each and at least one
                // intervening byte. Round up without adding one to MAX.
                calc(
                    "+",
                    calc("/", len.clone(), num(2)),
                    calc("%", len.clone(), num(2)),
                )
            } else if matches && width > 1 {
                // Match offsets count non-overlapping byte strings.
                calc("/", len.clone(), num(width))
            } else {
                len.clone()
            };
            Size::Fields {
                bound,
                // Ordinary split also owes a potentially empty tail.
                // Compare the last index directly to avoid len + 1.
                inclusive: !(matches || words || terminate),
                count: remaining.as_ref().map(Local::get),
            }
        } else {
            Size::Unknown
        };
        let first = if reverse { len.clone() } else { num(0) };
        let stop = if reverse { num(0) } else { len.clone() };
        let pos = Local::new(scope, first.clone(), &mut init);
        let from = Local::new(scope, first, &mut init);
        let open = Local::new(scope, flag(true), &mut init);
        let mut test = open.get();
        let mut body = vec![];
        let mut active = compare("!=", pos.get(), stop.clone());
        let mut allow = flag(true);
        if let Some(n) = &remaining {
            test = both(test, compare(">", n.get(), num(0)));
            allow = compare(">", n.get(), num(1));
            active = both(allow.clone(), active);
        }
        let active = scope.save(active, &mut body);
        let previous = scope.save(from.get(), &mut body);
        let at = if counted {
            scope.save(select(allow.clone(), pos.get(), stop.clone()), &mut body)
        } else {
            scope.save(pos.get(), &mut body)
        };
        let edge = Local::new(scope, at.clone(), &mut body);
        let mut scan = vec![];
        let h = pattern.probe(scope, &data, at.clone(), &len, reverse, &mut scan)?;
        scan.extend(edge.set(h.edge.clone()));
        let step = select(
            both(h.matched.clone(), not(pattern.empty())),
            h.edge,
            h.next,
        );
        scan.extend(pos.set(step));

        // The empty pattern matches the final boundary exactly once.
        // Split still owes the trailing field on the next pull.
        let exhausted = if pattern.double_ended() {
            flag(false)
        } else {
            let last = Local::new(scope, flag(false), &mut init);
            let pending = scope.save(
                both(allow, both(not(last.get()), pattern.empty())),
                &mut body,
            );
            body.extend(last.set(not(active.clone())));
            pending
        };
        let found = scope.save(
            select(active.clone(), pattern::append(scan, h.matched), exhausted),
            &mut body,
        );
        let more = scope.save(either(active, found.clone()), &mut body);
        body.extend(open.set(more.clone()));
        let boundary = if reverse {
            (edge.get(), at.clone())
        } else {
            (at.clone(), edge.get())
        };
        let (lo, mut hi) = if matches {
            body.extend(unless(found, vec![], 0));
            boundary
        } else {
            // A consumed separator ends the previous interval. Reverse
            // inclusive splitting keeps it with the interval on its left.
            body.extend(unless(either(found.clone(), not(more)), vec![], 0));
            let update = if reverse && inclusive {
                at.clone()
            } else {
                edge.get()
            };
            body.extend(from.set(update));
            let (lo, hi) = if reverse {
                (boundary.1, previous)
            } else if inclusive {
                (previous, boundary.1)
            } else {
                (previous, boundary.0)
            };
            if let Some(n) = remaining {
                body.extend(n.change("-"));
            }
            if words {
                body.extend(unless(compare("!=", lo.clone(), hi.clone()), vec![], 0));
            } else if terminate {
                let partial = compare("!=", lo.clone(), hi.clone());
                let internal = if reverse {
                    let initial = Local::new(scope, flag(true), &mut init);
                    let seen = scope.save(not(initial.get()), &mut body);
                    body.extend(initial.set(flag(false)));
                    seen
                } else {
                    found
                };
                body.extend(unless(either(partial, internal), vec![], 0));
            }
            (lo, hi)
        };
        if lines {
            hi = line_end(&data, &len, &lo, &hi);
        }
        let part = text::text_range(&data, lo.clone(), hi);
        let item = if indices {
            let ty = Ty::Tuple(vec![Ty::U32, part.ty.clone()]);
            Expr::call(Op::Pack(vec![]), vec![lo, part], ty)
        } else {
            part
        };
        let n = cap.saturating_add(if pattern.double_ended() { 1 } else { 2 });
        Ok(Self {
            init,
            test,
            body,
            advance: vec![],
            size: Some(size),
            item: Some(item),
            limit: limit.or_else(|| (n <= 64).then_some(n)),
            place: None,
            depth: usize::from(!indices),
        })
    }
}
