//! One probe tests one position and computes both the non-overlapping
//! endpoint and the next search candidate. Pattern inputs are captured
//! once. A predicate is only called at actual scalar positions.
use super::*;
use expr::bounded_scan;

pub(in crate::soroban::frontend) struct Hit {
    pub matched: Expr,
    pub edge: Expr,
    pub next: Expr,
}

pub(in crate::soroban::frontend) enum Pattern {
    Byte(u8),
    Literal(Vec<u8>),
    Text { value: Expr, len: Expr },
    Predicate { input: Local, test: Expr },
}

fn off(pos: &Expr, amount: Expr, reverse: bool) -> Expr {
    calc(if reverse { "-" } else { "+" }, pos.clone(), amount)
}
fn prev(scope: &mut Scope<'_>, data: &Expr, pos: &Expr, end: &Expr, code: &mut Code) -> Expr {
    scope.nearest_boundary(data, end, calc("-", pos.clone(), num(1)), false, code)
}

impl Pattern {
    pub(in crate::soroban::frontend) fn whitespace(scope: &mut Scope<'_>, ascii: bool) -> Self {
        let input = Local::fresh(scope, Ty::Char);
        let test = chars::whitespace(&input.get().array_view(Ty::U32), ascii);
        Self::Predicate { input, test }
    }

    pub(in crate::soroban::frontend) fn new(
        scope: &mut Scope<'_>,
        raw: &E,
        init: &mut Code,
    ) -> Res<Self> {
        let e = borrows::strip(raw);
        if let E::Lit(lit) = e {
            match &lit.lit {
                syn::Lit::Char(c) if c.value().is_ascii() => {
                    return Ok(Self::Byte(c.value() as u8))
                }
                syn::Lit::Str(s) if s.value().len() <= 24 => {
                    return Ok(Self::Literal(s.value().into_bytes()))
                }
                _ => {}
            }
        }
        let name = path(e).ok();
        let predicate = matches!(e, E::Closure(_))
            || scope.captured(e).is_some()
            || name.as_ref().is_some_and(|id| {
                scope.defs.functions.contains_key(id) || scope.defs.templates.contains_key(id)
            });
        let input = Local::fresh(scope, Ty::Char);
        let test = if let Some(id) = name.as_deref().and_then(|s| {
            s.strip_prefix("char::")
                .filter(|name| name.starts_with("is_"))
        }) {
            if id.starts_with("is_ascii") {
                return Err("use a char predicate taking one scalar by value".into());
            }
            scope.char_method(input.get(), id, vec![])?
        } else if predicate {
            scope.callback_with_setup(e, vec![input.get()], &[0], Some(&Ty::Bool), Some(init))?
        } else {
            let value = owned_text::view(scope.expr(e, None)?);
            match &value.ty {
                Ty::Char => compare("==", input.get(), scope.save(value, init)),
                Ty::Text(_) => {
                    let value = scope.save(data(value)?, init);
                    let len = scope.save(arrays::len(&value), init);
                    return Ok(Self::Text { value, len });
                }
                Ty::Array(t, n) | Ty::Slice(t, n) if **t == Ty::Char && *n <= 64 => {
                    let n = *n;
                    let set = scope.save(value, init);
                    slices::contains(&set, input.get(), n)
                }
                _ => {
                    return Err(
                        "a str pattern needs a character, string, character list or predicate"
                            .into(),
                    )
                }
            }
        };
        Ok(Self::Predicate { input, test })
    }

    pub(in crate::soroban::frontend) fn double_ended(&self) -> bool {
        matches!(self, Self::Byte(_) | Self::Predicate { .. })
    }

    pub(in crate::soroban::frontend) fn empty(&self) -> Expr {
        match self {
            Self::Text { len, .. } => compare("==", len.clone(), num(0)),
            Self::Literal(s) => flag(s.is_empty()),
            _ => flag(false),
        }
    }

    // Requires pos < end going forward, or 0 < pos going backwards.
    // A nonempty UTF-8 needle can never match a continuation byte.
    // Empty needles instead advance exactly one complete scalar.
    pub(in crate::soroban::frontend) fn probe(
        &self,
        scope: &mut Scope<'_>,
        data: &Expr,
        pos: Expr,
        end: &Expr,
        reverse: bool,
        code: &mut Code,
    ) -> Res<Hit> {
        let one = || off(&pos, num(1), reverse);
        let available = if reverse {
            pos.clone()
        } else {
            calc("-", end.clone(), pos.clone())
        };
        let (matched, edge, next) = match self {
            Self::Byte(b) => {
                let at = if reverse { one() } else { pos.clone() };
                let matched = compare("==", byte_at(data, at), num(u32::from(*b)));
                (matched, one(), one())
            }
            Self::Predicate { input, test } => {
                let start = if reverse {
                    prev(scope, data, &pos, end, code)
                } else {
                    pos.clone()
                };
                let (ch, after) = decode(scope, data, start.clone(), code);
                code.extend(input.set(ch));
                let next = if reverse { start } else { after };
                (test.clone(), next.clone(), next)
            }
            Self::Literal(s) => {
                let n = num(s.len() as u32);
                let edge = off(&pos, n.clone(), reverse);
                let start = if reverse { &edge } else { &pos };
                let mut ok = flag(true);
                for (i, b) in s.iter().enumerate().rev() {
                    let at = calc("+", start.clone(), num(i as u32));
                    ok = both(compare("==", byte_at(data, at), num(u32::from(*b))), ok);
                }
                let next = if s.is_empty() {
                    scalar_step(scope, data, &pos, end, reverse, code)
                } else {
                    one()
                };
                let ok = both(compare("<=", n, available), ok);
                (ok, edge, next)
            }
            Self::Text { value, len } => {
                let edge = off(&pos, len.clone(), reverse);
                let start = if reverse { &edge } else { &pos };
                let mut scan = vec![];
                let at = Local::new(scope, num(0), &mut scan);
                let within = compare("<", at.get(), len.clone());
                let same = compare(
                    "==",
                    byte_at(data, calc("+", start.clone(), at.get())),
                    byte_at(value, at.get()),
                );
                let mut body = at.set(calc("+", at.get(), num(1)));
                body.extend(Expr::void().code);
                let cap = data
                    .ty
                    .sequence()
                    .unwrap()
                    .1
                    .min(value.ty.sequence().unwrap().1);
                scan.extend(bounded_scan(both(within, same).code, body, cap)?);
                scan.push(Step::Drop);
                let found = pattern::append(scan, compare("==", at.get(), len.clone()));
                let ok = both(compare("<=", len.clone(), available), found);
                let mut empty = vec![];
                let step = scalar_step(scope, data, &pos, end, reverse, &mut empty);
                let next = select(self.empty(), pattern::append(empty, step), one());
                (ok, edge, next)
            }
        };
        let matched = scope.save(matched, code);
        // A longer substring may extend beyond the end. Do not evaluate
        // checked pointer arithmetic on a path that did not match.
        let edge = scope.save(select(matched.clone(), edge, pos), code);
        let next = scope.save(next, code);
        Ok(Hit {
            matched,
            edge,
            next,
        })
    }
}

fn scalar_step(
    scope: &mut Scope<'_>,
    data: &Expr,
    pos: &Expr,
    end: &Expr,
    reverse: bool,
    code: &mut Code,
) -> Expr {
    if reverse {
        return prev(scope, data, pos, end, code);
    }
    let lead = scope.save(byte_at(data, pos.clone()), code);
    let short = |n| compare("<", lead.clone(), num(n));
    let width = select(
        short(128),
        num(1),
        select(short(224), num(2), select(short(240), num(3), num(4))),
    );
    calc("+", pos.clone(), width)
}

// Scan until a match (search), or the first rejection (trim). After
// a rejection skip the item before scanning from the other end. This
// is observable with a stateful trim_matches predicate.
struct Scan<'a> {
    text: &'a Expr,
    len: &'a Expr,
    pattern: &'a Pattern,
}

struct Found {
    at: Expr,
    edge: Expr,
    matched: Expr,
}

impl Scan<'_> {
    fn run(
        &self,
        scope: &mut Scope<'_>,
        dir: (bool, bool),
        stop: Expr,
        code: &mut Code,
    ) -> Res<Found> {
        let (reverse, trim) = dir;
        let first = if reverse { self.len.clone() } else { num(0) };
        let pos = Local::new(scope, first.clone(), code);
        let edge = Local::new(scope, first, code);
        let open = Local::new(scope, flag(true), code);
        let mut scan = vec![];
        let h = self
            .pattern
            .probe(scope, self.text, pos.get(), self.len, reverse, &mut scan)?;
        let ok = if trim {
            both(h.matched, compare("!=", h.edge.clone(), pos.get()))
        } else {
            compare("==", h.matched, flag(false))
        };
        scan.extend(open.set(ok));
        let (advance, candidate) = if trim {
            (h.edge, h.next)
        } else {
            (h.next, h.edge)
        };
        scan.extend(edge.set(select(open.get(), advance.clone(), candidate)));
        scan.extend(pos.set(select(open.get(), advance, pos.get())));
        scan.extend(Expr::void().code);
        let test = both(
            open.get(),
            compare(if reverse { ">" } else { "<" }, pos.get(), stop),
        );
        let cap = self.text.ty.sequence().unwrap().1;
        code.extend(bounded_scan(test.code, scan, cap)?);
        code.push(Step::Drop);
        Ok(Found {
            at: pos.get(),
            edge: edge.get(),
            matched: select(open.get(), self.pattern.empty(), flag(true)),
        })
    }

    fn anchored(&self, scope: &mut Scope<'_>, rev: bool, code: &mut Code) -> Res<(Expr, Expr)> {
        let mut inner = vec![];
        let p = if rev { self.len.clone() } else { num(0) };
        let probe = self
            .pattern
            .probe(scope, self.text, p, self.len, rev, &mut inner)?;
        let edge = Local::new(scope, num(0), code);
        inner.extend(edge.set(probe.edge));
        let matched = select(
            compare("==", self.len.clone(), num(0)),
            self.pattern.empty(),
            pattern::append(inner, probe.matched),
        );
        Ok((matched, edge.get()))
    }
}

pub(super) fn handles(id: &str) -> bool {
    matches!(
        id,
        "find"
            | "rfind"
            | "contains"
            | "starts_with"
            | "ends_with"
            | "strip_prefix"
            | "strip_suffix"
            | "split_once"
            | "rsplit_once"
            | "trim"
            | "trim_start"
            | "trim_end"
            | "trim_left"
            | "trim_right"
            | "trim_matches"
            | "trim_start_matches"
            | "trim_end_matches"
            | "trim_left_matches"
            | "trim_right_matches"
    )
}

impl Scope<'_> {
    pub(in super::super) fn search_text(&mut self, recv: Expr, id: &str, args: Args) -> Res<Expr> {
        let mut code = vec![];
        let input = self.save(data(recv)?, &mut code);
        let len = self.save(arrays::len(&input), &mut code);
        let trim = id.starts_with("trim");
        let blank = trim && !id.ends_with("matches");
        count(id, args.len(), usize::from(!blank))?;
        let pat = if blank {
            Pattern::whitespace(self, false)
        } else {
            Pattern::new(self, args[0], &mut code)?
        };
        let scan = Scan {
            text: &input,
            len: &len,
            pattern: &pat,
        };
        let part = |lo, hi| text_range(&input, lo, hi);
        let out = if trim {
            let left = !(id.contains("end") || id.contains("right"));
            let right = !(id.contains("start") || id.contains("left"));
            if left && right && !pat.double_ended() {
                return Err("trim_matches needs a character, character set or predicate searchable from both ends".into());
            }
            let (lo, stop) = if left {
                let start = scan.run(self, (false, true), len.clone(), &mut code)?;
                (start.at, start.edge)
            } else {
                (num(0), num(0))
            };
            let hi = if right {
                scan.run(self, (true, true), stop, &mut code)?.at
            } else {
                len.clone()
            };
            part(lo, hi)
        } else if matches!(
            id,
            "strip_prefix" | "strip_suffix" | "starts_with" | "ends_with"
        ) {
            let rev = matches!(id, "strip_suffix" | "ends_with");
            let (valid, edge) = scan.anchored(self, rev, &mut code)?;
            if id.starts_with("strip") {
                let rest = if rev {
                    part(num(0), edge)
                } else {
                    part(edge, len.clone())
                };
                slices::checked(valid, rest)
            } else {
                valid
            }
        } else {
            let rev = id.starts_with('r');
            let stop = if rev { num(0) } else { len.clone() };
            let found = scan.run(self, (rev, false), stop, &mut code)?;
            if id == "contains" {
                found.matched
            } else if id.ends_with("_once") {
                let (lo, hi) = if rev {
                    (found.edge, found.at)
                } else {
                    (found.at, found.edge)
                };
                let left = part(num(0), lo);
                let right = part(hi, len.clone());
                let ty = Ty::Tuple(vec![left.ty.clone(), right.ty.clone()]);
                slices::checked(
                    found.matched,
                    Expr::call(Op::Pack(vec![]), vec![left, right], ty),
                )
            } else {
                slices::checked(found.matched, if rev { found.edge } else { found.at })
            }
        };
        Ok(numbers::prefix(code, out))
    }
}
