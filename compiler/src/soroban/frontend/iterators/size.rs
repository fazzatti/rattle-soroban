//! Deferred size calculations from captured endpoints and adapter
//! arguments. A query must neither decode an item nor run a callback.
//! Keep the lower bound saturated and the upper bound optional on
//! overflow, even when the source words are wider than guest usize.
use super::*;
use pull::flag;

#[derive(Clone)]
pub(super) enum Size {
    Exact(Expr),
    Exhaustible(Box<Self>, Expr),
    Infinite,
    Unknown,
    // A fresh text iterator can rule out some positions before probing.
    // This is private search information. Rust still reports (0, None).
    Fields {
        bound: Expr,
        inclusive: bool,
        count: Option<Expr>,
    },
    Between(Expr, Expr),
    Wide {
        start: Expr,
        end: Expr,
        closed: bool,
    },
    Filter(Box<Self>),
    Cycle(Box<Self>),
    Join(Box<Self>, Box<Self>, bool),
    Step(Box<Self>, Expr),
    Take(Box<Self>, Expr),
    Skip(Box<Self>, Expr),
    Flatten(Box<Self>, Option<u32>),
}

fn max() -> Expr {
    number(u32::MAX)
}
fn minimum(a: Expr, b: Expr) -> Expr {
    binary("min", a, b, Ty::U32)
}
fn both(a: Expr, b: Expr) -> Expr {
    select(a, b, flag(false))
}

struct Bounds {
    low: Expr,
    // high equals usize::MAX whenever known is false.
    high: Expr,
    known: Expr,
}

impl Size {
    pub(super) fn range(start: &Local, end: &Local, closed: bool) -> Self {
        let width = start.ty.integer().unwrap().0;
        if width > 32 || (width == 32 && closed) {
            return Self::Wide {
                start: start.get(),
                end: end.get(),
                closed,
            };
        }
        let cast = |v: &Local| Expr::call(Op::IntCast, vec![v.get()], Ty::U32);
        let n = binary("wrapping_sub", cast(end), cast(start), Ty::U32);
        let n = if closed {
            binary("+", n, number(1), Ty::U32)
        } else {
            n
        };
        Self::Exact(select(
            predicate("<=", start.get(), end.get()),
            n,
            number(0),
        ))
    }

    pub(super) fn combine(a: &Traversal, b: &Traversal, zip: bool) -> Option<Self> {
        Some(Self::Join(
            Box::new(a.size.clone()?),
            Box::new(b.size.clone()?),
            zip,
        ))
    }

    fn exact(&self) -> bool {
        match self {
            Self::Exact(_) => true,
            Self::Exhaustible(s, _) | Self::Take(s, _) | Self::Skip(s, _) | Self::Step(s, _) => {
                s.exact()
            }
            Self::Join(a, b, true) => a.exact() && b.exact(),
            _ => false,
        }
    }

    fn evaluate(&self, scope: &mut Scope<'_>, code: &mut Code) -> Bounds {
        let add = |a, b| binary("+", a, b, Ty::U32);
        let sub = |a, b| binary("-", a, b, Ty::U32);
        let saturated = |value: Expr, ok: Expr| select(ok, value, max());
        let mut bounds = match self {
            Self::Exhaustible(s, done) => {
                let b = s.evaluate(scope, code);
                Bounds {
                    low: select(done.clone(), number(0), b.low),
                    high: select(done.clone(), number(0), b.high),
                    known: select(done.clone(), flag(true), b.known),
                }
            }
            Self::Infinite => Bounds {
                low: max(),
                high: max(),
                known: flag(false),
            },
            Self::Unknown | Self::Fields { .. } => Bounds {
                low: number(0),
                high: max(),
                known: flag(false),
            },
            Self::Between(low, high) => Bounds {
                low: low.clone(),
                high: high.clone(),
                known: flag(true),
            },
            Self::Exact(n) => {
                let v = scope.save(n.clone(), code);
                return Bounds {
                    low: v.clone(),
                    high: v,
                    known: flag(true),
                };
            }
            Self::Wide { start, end, closed } => {
                // A difference of ordered signed endpoints fits exactly in
                // an unsigned word of the same width. Test for the public
                // usize cap before accounting for an inclusive endpoint.
                let ty = match start.ty.integer().unwrap().0 {
                    32 => Ty::U32,
                    64 => Ty::U64,
                    _ => Ty::U128,
                };
                let cast = |e: Expr| Expr::call(Op::IntCast, vec![e], ty.clone());
                let dist = binary(
                    "wrapping_sub",
                    cast(end.clone()),
                    cast(start.clone()),
                    ty.clone(),
                );
                let d = scope.save(dist, code);
                let within = predicate(
                    "<=",
                    d.clone(),
                    Expr::literal(ty, u32::MAX - u32::from(*closed)),
                );
                let nonempty = scope.save(predicate("<=", start.clone(), end.clone()), code);
                let fits = scope.save(select(nonempty.clone(), within, flag(true)), code);
                let n = Expr::call(Op::IntCast, vec![d], Ty::U32);
                let n = if *closed { add(n, number(1)) } else { n };
                let n = scope.save(
                    select(nonempty, saturated(n, fits.clone()), number(0)),
                    code,
                );
                return Bounds {
                    low: n.clone(),
                    high: n,
                    known: fits,
                };
            }
            Self::Join(x, y, zip) => {
                let a = x.evaluate(scope, code);
                let b = y.evaluate(scope, code);
                if *zip {
                    Bounds {
                        low: minimum(a.low, b.low),
                        high: minimum(a.high, b.high),
                        known: select(a.known, flag(true), b.known),
                    }
                } else {
                    let fits = |x: Expr, y: Expr| predicate("<=", x, sub(max(), y));
                    let low_ok = fits(a.low.clone(), b.low.clone());
                    let high_ok = fits(a.high.clone(), b.high.clone());
                    Bounds {
                        low: saturated(add(a.low, b.low), low_ok),
                        high: saturated(add(a.high, b.high), high_ok.clone()),
                        known: both(both(a.known, b.known), high_ok),
                    }
                }
            }
            Self::Filter(prev) => {
                let mut b = prev.evaluate(scope, code);
                b.low = number(0);
                return b;
            }
            Self::Take(prev, n) => {
                let b = prev.evaluate(scope, code);
                Bounds {
                    low: minimum(b.low, n.clone()),
                    high: minimum(b.high, n.clone()),
                    known: flag(true),
                }
            }
            Self::Skip(prev, n) => {
                let b = prev.evaluate(scope, code);
                let reduce = |v: Expr| {
                    select(
                        predicate(">", v.clone(), n.clone()),
                        sub(v, n.clone()),
                        number(0),
                    )
                };
                Bounds {
                    low: reduce(b.low),
                    high: saturated(reduce(b.high), b.known.clone()),
                    known: b.known,
                }
            }
            Self::Step(prev, step) => {
                let b = prev.evaluate(scope, code);
                let rounds = |n: Expr| {
                    let last = sub(n.clone(), number(1));
                    let count = binary("/", last, step.clone(), Ty::U32);
                    select(
                        predicate("==", n, number(0)),
                        number(0),
                        add(count, number(1)),
                    )
                };
                Bounds {
                    low: rounds(b.low),
                    high: saturated(rounds(b.high), b.known.clone()),
                    known: b.known,
                }
            }
            Self::Cycle(prev) | Self::Flatten(prev, None) => {
                let b = prev.evaluate(scope, code);
                let empty = predicate("==", b.high, number(0));
                let low = if matches!(self, Self::Cycle(_)) {
                    select(predicate("==", b.low, number(0)), number(0), max())
                } else {
                    number(0)
                };
                Bounds {
                    low,
                    high: select(empty.clone(), number(0), max()),
                    known: empty,
                }
            }
            Self::Flatten(prev, Some(width)) => {
                let b = prev.evaluate(scope, code);
                if *width == 0 {
                    return Bounds {
                        low: number(0),
                        high: number(0),
                        known: flag(true),
                    };
                }
                let fits = |v: Expr| predicate("<=", v, number(u32::MAX / width));
                let scaled =
                    |v: Expr| saturated(binary("*", v.clone(), number(*width), Ty::U32), fits(v));
                let known = both(b.known, fits(b.high.clone()));
                Bounds {
                    low: scaled(b.low),
                    high: scaled(b.high),
                    known,
                }
            }
        };
        bounds.low = scope.save(bounds.low, code);
        bounds.high = scope.save(bounds.high, code);
        bounds.known = scope.save(bounds.known, code);
        bounds
    }
    pub(super) fn length(s: &Option<Self>, scope: &mut Scope<'_>) -> Res<Expr> {
        let s = s
            .as_ref()
            .filter(|s| s.exact())
            .ok_or("use a source with an exact guest length")?;
        if let Self::Exact(n) = s {
            return Ok(n.clone());
        }
        let mut code = vec![];
        let b = s.evaluate(scope, &mut code);
        Ok(pattern::append(code, b.low))
    }
    pub(super) fn hint(&self, scope: &mut Scope<'_>) -> Expr {
        let mut code = vec![];
        let b = self.evaluate(scope, &mut code);
        let high = slices::checked(b.known, b.high);
        let ty = Ty::Tuple(vec![Ty::U32, high.ty.clone()]);
        pattern::append(code, Expr::call(Op::Pack(vec![]), vec![b.low, high], ty))
    }
}
