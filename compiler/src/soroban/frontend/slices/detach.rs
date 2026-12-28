//! A one-sided split shortens a slice reference, never its backing
//! storage. A returned exclusive reference holds absolute endpoints in
//! the owner even if the caller goes on to consume the rest.
use super::*;
use views::View;

pub(in super::super) fn shared(m: &syn::ExprMethodCall) -> bool {
    m.method == "split_off_first"
        || m.method == "split_off_last"
        || (m.method == "split_off"
            && matches!(m.args.first().map(borrows::strip), Some(E::Range(_))))
}
pub(super) fn exclusive(m: &syn::ExprMethodCall) -> bool {
    matches!(
        m.method.to_string().as_str(),
        "split_off_mut" | "split_off_first_mut" | "split_off_last_mut"
    )
}

struct Cut {
    first: bool,
    point: Expr,
    length: Expr,
    valid: Expr,
    single: bool,
}

impl Scope<'_> {
    fn split_point(&mut self, m: &syn::ExprMethodCall, base: &Expr, code: &mut Code) -> Res<Cut> {
        let id = m.method.to_string();
        let single = id.contains("_first") || id.contains("_last");
        count(&id, m.args.len(), usize::from(!single))?;
        if single {
            let first = id.contains("_first");
            let length = self.save(len(base), code);
            let valid = compare(">", length.clone(), num(0));
            let point = if first {
                num(1)
            } else {
                calc("-", length.clone(), num(1))
            };
            return Ok(Cut {
                first,
                point,
                length,
                valid,
                single,
            });
        }
        let E::Range(range) = borrows::strip(&m.args[0]) else {
            return Err("split_off needs a one-sided range".into());
        };
        let (first, bound) = match (&range.start, &range.end) {
            (None, Some(x)) => (true, x),
            (Some(x), None) => (false, x),
            _ => return Err("use ..end, ..=end or start.. with split_off".into()),
        };
        // The argument belongs before any length test. Its value is
        // also the only endpoint that can be out of range.
        let bound = self.expr(bound, Some(&Ty::U32))?;
        let cut = self.save(bound, code);
        let length = self.save(len(base), code);
        let inclusive = matches!(range.limits, syn::RangeLimits::Closed(_));
        let valid = compare(
            if inclusive { "<" } else { "<=" },
            cut.clone(),
            length.clone(),
        );
        let point = if inclusive {
            calc("+", cut, num(1))
        } else {
            cut
        };
        Ok(Cut {
            first,
            point,
            length,
            valid,
            single,
        })
    }

    pub(super) fn detach(&mut self, m: &syn::ExprMethodCall, mutable: bool) -> Res<(Expr, View)> {
        if self.spec || m.turbofish.is_some() {
            return Err(
                "use split_off on a slice binding with inferred indices in the body".into(),
            );
        }
        let slot = self.writable(&m.receiver)?;
        let input = self.get(slot);
        if !matches!(input.ty, Ty::Slice(..)) {
            return Err("split_off shortens a slice binding. Use let mut rest = &row[..]".into());
        }
        let destination = match (self.aliases.get(&slot), mutable) {
            (None, false) => None,
            (Some(place), true) => Some((
                place.slot,
                place
                    .cursor()
                    .ok_or("use a let mut binding for the remaining slice")?,
            )),
            _ => {
                return Err(
                    "use split_off for shared slices and split_off_mut for exclusive slices".into(),
                )
            }
        };
        let mut code = vec![];
        let base = self.save(input, &mut code);
        let Cut {
            first,
            point,
            length,
            valid,
            single,
        } = self.split_point(m, &base, &mut code)?;
        // Preserve the receiver snapshot on failure even when argument
        // evaluation rebinds a local. A successful cut replaces it below.
        if !single {
            assign(&mut code, slot, base.clone());
        }
        // One guard covers the entire cut, including subtraction for
        // last on an empty slice and addition for ..=usize::MAX.
        let mut success = vec![];
        let point = self.save(point, &mut success);
        let (lo, hi, remaining) = if first {
            (num(0), point.clone(), segment(&base, point, length))
        } else {
            (point.clone(), length, segment(&base, num(0), point))
        };
        let mode = if let Some((owner, (start, end))) = destination {
            let absolute = |i| calc("+", index(start), i);
            // One end of the detached interval is already absolute.
            // Copy that endpoint before shortening the caller's cursor.
            let from = self.save_position(
                if first {
                    index(start)
                } else {
                    absolute(lo.clone())
                },
                &mut success,
            );
            let to = self.save_position(
                if first {
                    absolute(hi.clone())
                } else {
                    index(end)
                },
                &mut success,
            );
            let (moving, next) = if first { (start, to) } else { (end, from) };
            assign(&mut success, moving, index(next));
            if single {
                View::Item(owner, from)
            } else {
                View::Window(owner, from, to)
            }
        } else {
            View::Shared
        };
        assign(&mut success, slot, remaining);
        let piece = if single {
            item(base, lo)
        } else {
            segment(&base, lo, hi)
        };
        let target = piece.ty.clone().optional();
        let hit = pattern::append(success, outcomes::wrap(piece, &target));
        let result = select(valid, hit, outcomes::absent(None, &target));
        Ok((pattern::append(code, result), mode))
    }
}
