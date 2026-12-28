use super::*;

pub(super) fn none(ty: &Ty, defs: &Defs) -> Res<Expr> {
    let option = ty.clone().optional();
    option.valid(defs)?;
    Ok(outcomes::absent(None, &option))
}

pub(super) fn some(item: Expr) -> Expr {
    let ty = item.ty.clone().optional();
    outcomes::wrap(item, &ty)
}

fn finish_now(mut code: Code) -> Code {
    code.extend(Expr::void().code);
    code.push(Step::Leave(1));
    code
}

impl Scope<'_> {
    pub(in super::super) fn iterator_terminal(
        &mut self,
        m: &MethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let name = m.method.to_string();
        let id = name.as_str();
        if matches!(
            id,
            "next_if" | "next_if_eq" | "next_if_map" | "next_if_map_mut"
        ) {
            return self.conditional_pull(m, hint);
        }
        if matches!(id, "remainder" | "into_remainder") {
            if let E::MethodCall(source) = strip_parens(&m.receiver) {
                if chunks::source(source) {
                    return Ok(Some(self.chunk_remainder(source, m)?.1));
                }
            }
        }
        if !matches!(
            id,
            "fold"
                | "rfold"
                | "try_fold"
                | "try_rfold"
                | "try_for_each"
                | "reduce"
                | "sum"
                | "product"
                | "collect"
                | "partition"
                | "unzip"
                | "eq"
                | "ne"
                | "lt"
                | "le"
                | "gt"
                | "ge"
                | "cmp"
                | "partial_cmp"
                | "count"
                | "any"
                | "all"
                | "for_each"
                | "find"
                | "find_map"
                | "position"
                | "next"
                | "peek"
                | "next_back"
                | "nth"
                | "last"
                | "min"
                | "max"
                | "min_by"
                | "max_by"
                | "min_by_key"
                | "max_by_key"
                | "is_sorted"
                | "is_sorted_by"
                | "is_sorted_by_key"
                | "rfind"
                | "rposition"
                | "nth_back"
                | "size_hint"
                | "len"
        ) {
            return Ok(None);
        }
        let Some(pipeline) = Pipeline::parse(self, &m.receiver) else {
            return Ok(None);
        };
        if let Some(output) = self.seek_text(&pipeline, m)? {
            return Ok(Some(output));
        }
        if let Some(output) = self.scalar_terminal(&pipeline, m)? {
            return Ok(Some(output));
        }
        if let Some(output) = self.escape_terminal(&pipeline, m)? {
            return Ok(Some(output));
        }
        if id == "peek" {
            if !pipeline.peekable(self) {
                return Err("peek needs a peekable iterator".into());
            }
            if pipeline.adapters.is_empty() && m.args.is_empty() && m.turbofish.is_none() {
                // Without adapters a peekable pipeline is the named cursor.
                let c = cursor::named(self, pipeline.source).unwrap();
                c.available(self)?;
                return Ok(Some(c.peek()));
            }
        }
        // Rust's slice ChunkBy::last goes directly to next_back.
        // Its predicate can have observable effects.
        let id = if id == "last"
            && pipeline.adapters.is_empty()
            && matches!(pipeline.source,E::MethodCall(s) if s.method=="chunk_by")
        {
            "next_back"
        } else {
            id
        };
        let limit = loop_bound(&m.attrs)?;
        let tally = pipeline.filtered_count(self, m, limit);
        // A named iterator has observable cursor state after a miss. Even
        // a fresh adapter may count different items or invoke user code.
        let direct_field = matches!(id, "nth" | "nth_back")
            && m.args.len() == 1
            && m.turbofish.is_none()
            && pipeline.adapters.is_empty()
            && pipeline.by_ref.is_none()
            && !pipeline.fallible
            && matches!(pipeline.source, E::MethodCall(s) if fields::source(s) || groups::source(s));
        let reverse = matches!(
            id,
            "rfold" | "try_rfold" | "next_back" | "nth_back" | "rfind" | "rposition"
        );
        let mut walk = match pipeline.direct_case(self)? {
            Some((source, v)) if v.ty == Ty::Char => {
                Traversal::character(self, source, v, limit, reverse, None)?
            }
            Some((source, v)) => {
                let text = self.text_case_copy(v, source)?;
                return self
                    .method(text, id, m.args.iter().collect(), hint)
                    .map(Some);
            }
            None => {
                let access = match id {
                    "len" | "size_hint" => Access::Read,
                    "next" | "next_back" | "nth" | "nth_back" | "rfind" | "find" | "find_map"
                    | "any" | "all" | "position" | "rposition" | "try_for_each" | "try_fold"
                    | "try_rfold" => Access::Advance,
                    _ => Access::Take,
                };
                pipeline.traverse(self, limit, reverse, None, access, None)?
            }
        };
        if let Some(count) = tally {
            return Ok(Some(count));
        }
        if let Some(Size::Fields {
            bound,
            inclusive,
            count,
        }) = walk.size.as_ref().filter(|_| direct_field)
        {
            // Keep all ordinary traversal validation and setup. In
            // particular splitn's count is captured before the nth index.
            let mut init = std::mem::take(&mut walk.init);
            let index = self.expr(&m.args[0], Some(&Ty::U32))?;
            let left = Local::new(self, index, &mut init);
            let mut possible = predicate(
                if *inclusive { "<=" } else { "<" },
                left.get(),
                bound.clone(),
            );
            if let Some(count) = count {
                possible = select(
                    possible,
                    predicate("<", left.get(), count.clone()),
                    pull::flag(false),
                );
            }
            // A field is a view of an immutable source, optionally paired
            // with its start offset. The selected endpoints stay live at
            // the immediate exit. Materialize that one view after the
            // loop so tuple allocation never forces per-probe unrolling.
            let item = walk.item.take().unwrap();
            let absent = none(&item.ty, self.defs)?;
            let found = Local::new(self, pull::flag(false), &mut init);
            let mut tail = unless(predicate("==", left.get(), number(0)), left.change("-"), 0);
            tail.extend(finish_now(found.set(pull::flag(true))));
            tail.extend(Expr::void().code);
            let hit = select(possible, walk.finish(tail, found.get())?, pull::flag(false));
            return Ok(Some(pattern::append(init, select(hit, some(item), absent))));
        }
        if matches!(id, "size_hint" | "len") && m.turbofish.is_none() && m.args.is_empty() {
            let size = if id == "len" {
                Size::length(&walk.size, self)?
            } else {
                walk.size
                    .ok_or("iterator has no known usize size hint")?
                    .hint(self)
            };
            return Ok(Some(pattern::append(walk.init, size)));
        }
        if walk.place.is_some()
            && !matches!(
                id,
                "try_fold"
                    | "try_rfold"
                    | "try_for_each"
                    | "fold"
                    | "rfold"
                    | "for_each"
                    | "any"
                    | "all"
                    | "count"
                    | "find_map"
            )
        {
            return Err("consume mutable iterator items in a callback".into());
        }
        if matches!(id, "next" | "next_back" | "peek") && !control::reaches(&walk.body, 0) {
            walk.limit = Some(walk.limit.unwrap_or(1).min(1));
        }
        let item = self.save(walk.item.take().unwrap(), &mut walk.body);
        if matches!(id, "collect" | "partition" | "unzip") {
            return walk.collect_into(self, m, hint, item).map(Some);
        }
        if matches!(
            id,
            "eq" | "ne" | "lt" | "le" | "gt" | "ge" | "cmp" | "partial_cmp"
        ) && m.turbofish.is_none()
        {
            return walk.lexical(self, m, item, limit).map(Some);
        }
        if let Some(params) = &m.turbofish {
            let Some(syn::GenericArgument::Type(t)) = params.args.first() else {
                return Err("expected an iterator result type".into());
            };
            if !matches!(id, "sum" | "product")
                || params.args.len() != 1
                || self.local_type(t)? != item.ty
            {
                return Err("sum or product requires the iterator's numeric type".into());
            }
        }
        let mut tail = vec![];
        let args = m.args.iter().collect::<Vec<_>>();
        let result = match (id, args.as_slice()) {
            ("sum" | "product", []) if item.ty.arithmetic_wrapper().is_some() => {
                let word = item.ty.arithmetic_wrapper().unwrap().1.clone();
                let initial =
                    Expr::literal(word, u8::from(id == "product")).array_view(item.ty.clone());
                let total = Local::new(self, initial, &mut walk.init);
                let op = if id == "sum" { "+" } else { "*" };
                tail.extend(total.set(self.wrapper_op(op, total.get(), item)?));
                total.get()
            }
            ("sum" | "product", []) if item.ty.primitive() => {
                let initial = Expr::literal(item.ty.clone(), u8::from(id == "product"));
                let total = Local::new(self, initial, &mut walk.init);
                let op = if id == "sum" { "+" } else { "*" };
                tail.extend(total.set(binary(op, total.get(), item, total.ty.clone())));
                total.get()
            }
            ("count", []) => {
                let total = Local::new(self, number(0), &mut walk.init);
                tail.extend(total.change("+"));
                total.get()
            }
            ("try_fold" | "try_rfold", [_, _]) | ("try_for_each", [_]) => {
                let each = id == "try_for_each";
                let init = if each {
                    Expr::void()
                } else {
                    let inner = hint.and_then(outcomes::parts).map(|(ty, _)| ty);
                    self.expr(args[0], inner)?
                };
                let acc = Local::new(self, init, &mut walk.init);
                let inputs = if each {
                    vec![item]
                } else {
                    vec![acc.get(), item]
                };
                let v = self.inline(
                    args.last().unwrap(),
                    inputs,
                    &[if each { walk.depth } else { 0 }, walk.depth],
                    hint,
                    Some(&mut walk.init),
                    walk.place.clone(),
                )?;
                if outcomes::parts(&v.ty).is_none_or(|(t, _)| *t != acc.ty) {
                    return Err(format!(
                        "{id} needs an Option or Result containing {:?}",
                        acc.ty
                    ));
                }
                let first = outcomes::wrap(acc.get(), &v.ty);
                let current = Local::new(self, first, &mut walk.init);
                tail.extend(current.set(v));
                tail.extend(unless(outcomes::present(&current.get()), vec![], 1));
                if !each {
                    tail.extend(acc.set(outcomes::get(&current.get(), &acc.ty)));
                }
                current.get()
            }
            ("fold" | "rfold", [initial, op]) => {
                let init = self.expr(initial, hint)?;
                let acc = Local::new(self, init, &mut walk.init);
                let v = self.inline(
                    op,
                    vec![acc.get(), item],
                    &[0, walk.depth],
                    Some(&acc.ty),
                    Some(&mut walk.init),
                    walk.place.clone(),
                )?;
                tail.extend(acc.set(v));
                acc.get()
            }
            ("for_each", [f]) => {
                tail.extend(
                    self.inline(
                        f,
                        vec![item],
                        &[walk.depth],
                        Some(&Ty::Void),
                        Some(&mut walk.init),
                        walk.place.clone(),
                    )?
                    .code,
                );
                tail.push(Step::Drop);
                Expr::void()
            }
            ("any" | "all", [f]) => {
                let all = id == "all";
                let flag = Local::new(self, Expr::literal(Ty::Bool, u8::from(all)), &mut walk.init);
                let test = self.inline(
                    f,
                    vec![item],
                    &[walk.depth],
                    Some(&Ty::Bool),
                    Some(&mut walk.init),
                    walk.place.clone(),
                )?;
                let proceed = predicate("==", test, flag.get());
                tail.extend(unless(
                    proceed,
                    flag.set(Expr::literal(Ty::Bool, u8::from(!all))),
                    1,
                ));
                flag.get()
            }
            ("min_by" | "max_by" | "min_by_key" | "max_by_key", [f]) => {
                walk.choose_by(self, item, id, f, &mut tail)?
            }
            ("is_sorted", []) | ("is_sorted_by" | "is_sorted_by_key", [_]) => {
                walk.sorted(self, item, id, &args, &mut tail)?
            }
            ("min" | "max", []) | ("reduce", [_]) => {
                let init = none(&item.ty, self.defs)?;
                let best = Local::new(self, init, &mut walk.init);
                let found = outcomes::present(&best.get());
                let before = outcomes::get(&best.get(), &item.ty);
                let merged = if let Some(f) = args.first() {
                    self.callback_with_setup(
                        f,
                        vec![before, item.clone()],
                        &[walk.depth, walk.depth],
                        Some(&item.ty),
                        Some(&mut walk.init),
                    )?
                } else {
                    self.arithmetic(id, before, item.clone())?
                };
                tail.extend(best.set(some(select(found, merged, item))));
                best.get()
            }
            ("find_map", [f]) => {
                let mapped = self.inline(
                    f,
                    vec![item],
                    &[walk.depth],
                    hint,
                    Some(&mut walk.init),
                    walk.place.clone(),
                )?;
                let (Ty::Option(t) | Ty::LocalOption(t)) = &mapped.ty else {
                    return Err("find_map needs an Option result".into());
                };
                let first = Local::new(self, none(t, self.defs)?, &mut walk.init);
                tail.extend(first.set(mapped));
                let empty = predicate(
                    "==",
                    outcomes::present(&first.get()),
                    Expr::literal(Ty::Bool, 0),
                );
                tail.extend(unless(empty, vec![], 1));
                first.get()
            }
            ("find" | "position" | "rfind" | "rposition", [_])
            | ("nth" | "nth_back", [_])
            | ("next" | "peek" | "next_back" | "last", []) => {
                let position = matches!(id, "position" | "rposition");
                let output = if position { &Ty::U32 } else { &item.ty };
                let v = Local::new(self, none(output, self.defs)?, &mut walk.init);
                let candidate = match id {
                    "find" | "position" | "rfind" | "rposition" => {
                        let test = self.callback_with_setup(
                            args[0],
                            vec![item.clone()],
                            &[walk.depth + usize::from(!position)],
                            Some(&Ty::Bool),
                            Some(&mut walk.init),
                        )?;
                        if id == "rposition" {
                            let n = Size::length(&walk.size, self)?;
                            let pos = Local::new(self, n, &mut walk.init);
                            tail.extend(pos.change("-"));
                            tail.extend(unless(test, vec![], 0));
                            pos.get()
                        } else if position {
                            let ordinal = Local::new(self, number(0), &mut walk.init);
                            tail.extend(unless(test, ordinal.change("+"), 0));
                            ordinal.get()
                        } else {
                            tail.extend(unless(test, vec![], 0));
                            item
                        }
                    }
                    "nth" | "nth_back" => {
                        let n = self.expr(args[0], Some(&Ty::U32))?;
                        let left = Local::new(self, n, &mut walk.init);
                        tail.extend(unless(
                            predicate("==", left.get(), number(0)),
                            left.change("-"),
                            0,
                        ));
                        item
                    }
                    _ => item,
                };
                let write = v.set(some(candidate));
                tail.extend(if id == "last" {
                    write
                } else {
                    finish_now(write)
                });
                v.get()
            }
            _ => return Err(format!("invalid iterator terminal {id} for {:?}", item.ty)),
        };
        tail.extend(Expr::void().code);
        walk.finish(tail, result).map(Some)
    }
}
