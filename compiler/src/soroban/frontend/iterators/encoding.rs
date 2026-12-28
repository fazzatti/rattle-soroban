//! Produce escaped ASCII bytes and UTF-8 chunks on demand. Neither
//! iterator decodes an item before it is requested.
use super::*;
use arrays::{item, len};
use numbers::ascii::{escape_item, escape_width};
use slices::{calc, segment};

pub(super) fn source(m: &MethodCall) -> bool {
    m.method == "escape_ascii" || m.method == "utf8_chunks"
}

impl Traversal {
    pub(super) fn encoded(
        scope: &mut Scope<'_>,
        m: &MethodCall,
        limit: Option<u32>,
        reverse: bool,
    ) -> Res<Self> {
        let id = m.method.to_string();
        let data = source_bytes(scope, m)?;
        let cap = data.ty.sequence().unwrap().1;
        let mut init = vec![];
        let data = scope.save(data, &mut init);
        let length = scope.save(len(&data), &mut init);
        let cursor = Local::new(
            scope,
            if reverse { length.clone() } else { number(0) },
            &mut init,
        );
        let test = if reverse {
            predicate(">", cursor.get(), number(0))
        } else {
            predicate("<", cursor.get(), length.clone())
        };
        let mut body = vec![];
        let mut advance = vec![];
        let (out, size, max) = if id == "escape_ascii" {
            let offset = Local::new(scope, number(0), &mut init);
            let at = if reverse {
                calc("-", cursor.get(), number(1))
            } else {
                cursor.get()
            };
            let byte = scope.save(item(data, at), &mut body);
            let n = scope.save(escape_width(byte.clone()), &mut body);
            let next = calc("+", offset.get(), number(1));
            let index = if reverse {
                calc("-", n.clone(), next.clone())
            } else {
                offset.get()
            };
            let value = escape_item(byte, n.clone(), index);
            let reset = scope.save(predicate("==", next.clone(), n), &mut body);
            advance.extend(cursor.set(select(
                reset.clone(),
                calc(if reverse { "-" } else { "+" }, cursor.get(), number(1)),
                cursor.get(),
            )));
            advance.extend(offset.set(select(reset, number(0), next)));
            let size = Size::Flatten(Box::new(Size::Exact(length)), None);
            (value, size, cap.saturating_mul(4))
        } else {
            if reverse {
                return Err("UTF-8 chunks are a forward iterator".into());
            }
            let (valid, end) = text::scan(scope, &data, cursor.get(), &length, limit, &mut body)?;
            let prefix = segment(&data, cursor.get(), valid.clone()).array_view(Ty::Text(cap));
            let invalid = segment(&data, valid, end.clone());
            advance.extend(cursor.set(end));
            let pair = Expr::call(
                Op::Pack(vec![]),
                vec![prefix, invalid],
                text::chunk_fields(cap),
            );
            (pair.array_view(Ty::Utf8Chunk(cap)), Size::Unknown, cap)
        };
        Ok(Self {
            init,
            test,
            body,
            advance,
            size: Some(size),
            item: Some(out),
            place: None,
            depth: 0,
            limit: limit.or_else(|| (max <= 64).then_some(max)),
        })
    }
}

fn source_bytes(scope: &mut Scope<'_>, m: &MethodCall) -> Res<Expr> {
    let id = m.method.to_string();
    count(&id, m.args.len(), 0)?;
    if m.turbofish.is_some() {
        return Err("byte iteration takes no type arguments".into());
    }
    let value = scope.expr(&m.receiver, None)?;
    let data = match value.ty {
        Ty::U8 if id == "escape_ascii" => arrays::pack(Ty::U8, vec![value]),
        Ty::BytesN(n) => value.array_view(Ty::Array(Box::new(Ty::U8), n)),
        _ if matches!(value.ty.sequence(), Some((Ty::U8, _))) => value,
        _ => return Err("expected U8 or a slice of bytes".into()),
    };

    Ok(data)
}

// Counting and positional access can skip whole escapes without
// materializing an intermediate byte or repeatedly testing its width.
impl Scope<'_> {
    pub(super) fn escape_terminal(
        &mut self,
        p: &Pipeline<'_>,
        terminal: &MethodCall,
    ) -> Res<Option<Expr>> {
        let E::MethodCall(m) = p.source else {
            return Ok(None);
        };
        if m.method != "escape_ascii"
            || !p
                .adapters
                .iter()
                .all(|a| a.method == "rev" && a.args.is_empty() && a.turbofish.is_none())
            || !terminal.attrs.is_empty()
            || terminal.turbofish.is_some()
        {
            return Ok(None);
        }
        let id = terminal.method.to_string();
        let count_only = id == "count";
        let nth = matches!(id.as_str(), "nth" | "nth_back");
        if !count_only && !nth && !matches!(id.as_str(), "next" | "next_back" | "last") {
            return Ok(None);
        }
        count(&id, terminal.args.len(), usize::from(nth))?;
        let reverse = matches!(id.as_str(), "last" | "nth_back" | "next_back")
            ^ !p.adapters.len().is_multiple_of(2);
        let mut init = vec![];
        let data = source_bytes(self, m)?;
        let cap = data.ty.sequence().unwrap().1;
        let data = self.save(data, &mut init);
        let size = self.save(len(&data), &mut init);
        let mut body = vec![];
        let pos = Local::new(self, number(0), &mut init);
        let cursor = if reverse {
            calc("-", calc("-", size.clone(), number(1)), pos.get())
        } else {
            pos.get()
        };
        let b = self.save(item(data, cursor), &mut body);
        let width = self.save(escape_width(b.clone()), &mut body);
        let output = if count_only {
            let n = Local::new(self, number(0), &mut init);
            body.extend(n.set(calc("+", n.get(), width)));
            n
        } else {
            let skip = if nth {
                self.expr(&terminal.args[0], Some(&Ty::U32))?
            } else {
                number(0)
            };
            let skip = Local::new(self, skip, &mut init);
            let index = if reverse {
                calc("-", calc("-", width.clone(), number(1)), skip.get())
            } else {
                skip.get()
            };
            let output = Local::new(self, terminal::none(&Ty::U8, self.defs)?, &mut init);
            let mut done = output.set(terminal::some(escape_item(b, width.clone(), index)));
            done.extend(Expr::void().code);
            done.push(Step::Leave(0));
            body.extend(predicate("<", skip.get(), width.clone()).code);
            body.push(Step::If(done, Expr::void().code));
            body.push(Step::Drop);
            body.extend(skip.set(calc("-", skip.get(), width)));
            output
        };
        body.extend(pos.change("+"));
        body.extend(Expr::void().code);
        let guard = predicate("<", pos.get(), size);
        init.extend(scoped(expr::bounded_scan(guard.code, body, cap)?));
        init.push(Step::Drop);
        Ok(Some(pattern::append(init, output.get())))
    }
}
