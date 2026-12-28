//! Each adapter sees only the items yielded by its predecessor. Early
//! skips branch to the increment, stopping conditions leave the traversal.
use super::*;

impl Traversal {
    pub(super) fn adapt(
        &mut self,
        scope: &mut Scope<'_>,
        m: &MethodCall,
        exact: &mut bool,
        backwards: bool,
    ) -> Res<()> {
        let id = m.method.to_string();
        let args = m.args.iter().collect::<Vec<_>>();
        if m.turbofish.is_some() {
            return Err(format!("infer the iterator adapter type for {id}"));
        }
        if self.place.is_some() && matches!(id.as_str(), "copied" | "cloned" | "enumerate" | "scan")
        {
            return Err("map each mutable iterator item to an owned value first".into());
        }
        let input = self.item.take().unwrap();
        let next = match (id.as_str(), args.as_slice()) {
            ("rev" | "fuse" | "by_ref" | "peekable", []) => input,
            ("copied" | "cloned", []) if self.depth > 0 => input,
            ("unwrapped", []) if matches!(input.ty, Ty::LocalResult(..) | Ty::Result(..)) => {
                scope.method(input, "unwrap", vec![], None)?
            }

            ("enumerate", []) => {
                let start = if backwards {
                    Size::length(&self.size, scope)?
                } else {
                    number(0)
                };
                let ordinal = Local::new(scope, start, &mut self.init);
                let pos = if backwards {
                    self.body.extend(ordinal.change("-"));
                    ordinal.get()
                } else {
                    let pos = scope.save(ordinal.get(), &mut self.body);
                    self.body.extend(ordinal.change("+"));
                    pos
                };
                scope.pair_value(pos, input, [0, self.depth], &mut self.body)
            }
            ("map", [f]) => scope.inline(
                f,
                vec![input],
                &[self.depth],
                None,
                Some(&mut self.init),
                self.place.take(),
            )?,
            ("inspect", [f]) => {
                let saved = scope.save(input, &mut self.body);
                self.body.extend(
                    scope
                        .callback_with_setup(
                            f,
                            vec![saved.clone()],
                            &[self.depth + 1],
                            Some(&Ty::Void),
                            Some(&mut self.init),
                        )?
                        .code,
                );
                self.body.push(Step::Drop);
                saved
            }
            ("filter" | "take_while" | "skip_while", [f]) => {
                let saved = scope.save(input, &mut self.body);
                let test = scope.callback_with_setup(
                    f,
                    vec![saved.clone()],
                    &[self.depth + 1],
                    Some(&Ty::Bool),
                    Some(&mut self.init),
                )?;
                if id == "skip_while" {
                    let skipping = Local::new(scope, Expr::literal(Ty::Bool, 1), &mut self.init);
                    let keep = select(
                        skipping.get(),
                        predicate("==", test, Expr::literal(Ty::Bool, 0)),
                        Expr::literal(Ty::Bool, 1),
                    );
                    self.body.extend(unless(keep, vec![], 0));
                    self.body.extend(skipping.set(Expr::literal(Ty::Bool, 0)));
                } else {
                    self.body
                        .extend(unless(test, vec![], u32::from(id == "take_while")));
                }
                saved
            }
            ("scan", [initial, f]) => {
                let start = scope.expr(initial, None)?;
                let state = Local::new(scope, start, &mut self.init);
                let source = scope.save(input, &mut self.body);
                let v = scope.inline_at(
                    f,
                    vec![state.get(), source],
                    &[1, self.depth],
                    None,
                    Some(&mut self.init),
                    Some((0, borrows::Place::whole(state.index))),
                )?;
                let (Ty::Option(t) | Ty::LocalOption(t)) = v.ty.clone() else {
                    return Err("scan needs an Option result".into());
                };
                let saved = scope.save(v, &mut self.body);
                self.body
                    .extend(unless(outcomes::present(&saved), vec![], 1));
                outcomes::get(&saved, &t)
            }
            ("filter_map" | "map_while", [f]) => {
                let v = scope.inline(
                    f,
                    vec![input],
                    &[self.depth],
                    None,
                    Some(&mut self.init),
                    self.place.take(),
                )?;
                let (Ty::Option(t) | Ty::LocalOption(t)) = v.ty.clone() else {
                    return Err(format!("{id} needs an Option result"));
                };
                let saved = scope.save(v, &mut self.body);
                let test = outcomes::present(&saved);
                self.body
                    .extend(unless(test, vec![], u32::from(id == "map_while")));
                outcomes::get(&saved, &t)
            }
            ("take" | "skip", [n]) if backwards => {
                let count = scope.expr(n, Some(&Ty::U32))?;
                let n = scope.save(count, &mut self.init);
                let before = Size::length(&self.size, scope)?;
                let available = scope.save(before, &mut self.init);
                let short = binary("min", available.clone(), n.clone(), Ty::U32);
                let remaining = Local::new(
                    scope,
                    binary("-", available, short, Ty::U32),
                    &mut self.init,
                );
                if id == "take" {
                    // In reverse, take(0) reads nothing. For a nonempty
                    // take, first consume the excess tail of the source.
                    self.test = select(
                        predicate(">", n.clone(), number(0)),
                        self.test.clone(),
                        pull::flag(false),
                    );
                    self.size = self.size.take().map(|s| Size::Take(Box::new(s), n));
                    let value = scope.save(input, &mut self.body);
                    self.body.extend(unless(
                        predicate("==", remaining.get(), number(0)),
                        remaining.change("-"),
                        0,
                    ));
                    value
                } else {
                    // skip(n) stops at the excluded prefix without ever
                    // asking the underlying iterator for those items.
                    self.size = self.size.take().map(|s| Size::Skip(Box::new(s), n));
                    self.test = select(
                        predicate(">", remaining.get(), number(0)),
                        self.test.clone(),
                        pull::flag(false),
                    );
                    self.body.extend(remaining.change("-"));
                    input
                }
            }
            ("take", [n]) => {
                // Stop before touching a subsequent element, even when its
                // wire type is invalid or an earlier callback has effects.
                let count = scope.expr(n, Some(&Ty::U32))?;
                let left = Local::new(scope, count, &mut self.init);
                self.size = self
                    .size
                    .take()
                    .map(|s| Size::Take(Box::new(s), left.get()));
                let more = predicate(">", left.get(), number(0));
                self.test = select(more, self.test.clone(), Expr::literal(Ty::Bool, 0));
                self.body.extend(left.change("-"));
                if *exact && self.limit.is_none() {
                    self.limit = unsigned(n).ok().filter(|n| *n <= 64);
                }
                input
            }
            ("skip" | "step_by", [n]) => {
                let count = scope.expr(n, Some(&Ty::U32))?;
                let left = Local::new(scope, count, &mut self.init);
                let step = if id == "step_by" {
                    let test = predicate(">", left.get(), number(0));
                    self.init
                        .extend(Expr::call(Op::Assert, vec![test], Ty::Void).code);
                    self.init.push(Step::Drop);
                    let stride =
                        scope.save(binary("-", left.get(), number(1), Ty::U32), &mut self.init);
                    let trim = if backwards {
                        let size = Size::length(&self.size, scope)?;
                        let len = scope.save(size, &mut self.init);
                        let tail = binary("-", len.clone(), number(1), Ty::U32);
                        select(
                            predicate("==", len, number(0)),
                            number(0),
                            binary("%", tail, left.get(), Ty::U32),
                        )
                    } else {
                        number(0)
                    };
                    self.size = self.size.take().map(|s| {
                        Size::Step(Box::new(s), binary("+", stride.clone(), number(1), Ty::U32))
                    });
                    self.init.extend(left.set(trim));
                    Some(stride)
                } else {
                    self.size = self
                        .size
                        .take()
                        .map(|s| Size::Skip(Box::new(s), left.get()));
                    None
                };
                // Consume the preceding map/inspect even on skipped items.
                let saved = scope.save(input, &mut self.body);
                self.body.extend(unless(
                    predicate("==", left.get(), number(0)),
                    left.change("-"),
                    0,
                ));
                if let Some(step) = step {
                    self.body.extend(left.set(step));
                }
                saved
            }
            _ => return Err(format!("invalid iterator adapter {id}")),
        };
        if !matches!(
            id.as_str(),
            "rev"
                | "fuse"
                | "by_ref"
                | "peekable"
                | "copied"
                | "cloned"
                | "unwrapped"
                | "map"
                | "inspect"
                | "enumerate"
                | "take"
        ) {
            *exact = false;
            if !matches!(id.as_str(), "step_by" | "skip") {
                self.size = self.size.take().map(|s| Size::Filter(Box::new(s)));
            }
        }
        if matches!(
            id.as_str(),
            "copied" | "cloned" | "map" | "map_while" | "filter_map" | "enumerate" | "scan"
        ) {
            self.depth = 0;
        }
        self.item = Some(next);
        Ok(())
    }
}
