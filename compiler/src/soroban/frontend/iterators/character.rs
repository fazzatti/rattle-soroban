//! Scalar-to-scalar sequences. A case mapping can produce up to three
//! values. A Unicode escape uses a backslash, u, two braces and one
//! to six lowercase hex digits.
use super::*;
use slices::{calc, compare, num};

pub(super) fn source(m: &MethodCall) -> bool {
    matches!(
        m.method.to_string().as_str(),
        "escape_debug" | "escape_default" | "escape_unicode" | "to_lowercase" | "to_uppercase"
    )
}

fn ascii(c: char) -> Expr {
    num(c as u32)
}

pub(super) fn mapping(x: &Expr, table: Unicode, i: u32) -> Expr {
    Expr::call(Op::Unicode(table), vec![x.clone(), num(i)], Ty::U32)
}

pub(super) struct Escape {
    pub length: Expr,
    second: Expr,
    scalar: Expr,
}
impl Escape {
    pub(super) fn new(
        scope: &mut Scope<'_>,
        x: &Expr,
        kind: &str,
        initial: Option<Expr>,
        code: &mut Code,
    ) -> Self {
        let is = |c: char| compare("==", x.clone(), ascii(c));
        let mut width = Expr::call(Op::Bits(BitOp::UnicodeWidth), vec![x.clone()], Ty::U32);
        let mut second = num(0);
        if kind != "escape_unicode" {
            let debug = kind == "escape_debug";
            let escaped = if debug {
                let first = chars::property(x, 64);
                let table = if let Some(first_char) = initial {
                    select(first_char, first, chars::property(x, 128))
                } else {
                    first
                };
                // The two-character backslash forms take priority
                // below. For every other ASCII scalar, printable bytes
                // never need the Unicode properties table.
                select(
                    compare("<", x.clone(), num(128)),
                    compare(">", calc("wrapping_sub", x.clone(), num(32)), num(94)),
                    table,
                )
            } else {
                compare(">", calc("wrapping_sub", x.clone(), num(32)), num(94))
            };
            for (c, letter) in [
                ('\t', 't'),
                ('\r', 'r'),
                ('\n', 'n'),
                ('\\', '\\'),
                ('\'', '\''),
                ('"', '"'),
            ] {
                second = select(is(c), ascii(letter), second);
            }
            if debug {
                second = select(is('\0'), ascii('0'), second);
            }
            second = scope.save(
                select(compare(">", x.clone(), num(92)), num(0), second),
                code,
            );
            width = select(
                compare("!=", second.clone(), num(0)),
                num(2),
                select(escaped, width, num(1)),
            );
        }
        Self {
            length: scope.save(width, code),
            second,
            scalar: x.clone(),
        }
    }

    pub(super) fn at(self, scope: &mut Scope<'_>, index: Expr, code: &mut Code) -> Expr {
        let i = scope.save(index, code);
        // The iterator guards the index. Only rendering a single position
        // in the already selected form is shared across char and str.
        Expr::call(
            Op::Bits(BitOp::EscapeAt),
            vec![self.scalar, i, self.length, self.second],
            Ty::U32,
        )
        .array_view(Ty::Char)
    }
}

impl Traversal {
    pub(super) fn character(
        scope: &mut Scope<'_>,
        m: &MethodCall,
        value: Expr,
        limit: Option<u32>,
        reverse: bool,
        nth: Option<&E>,
    ) -> Res<Self> {
        let id = m.method.to_string();
        count(&id, m.args.len(), 0)?;
        if value.ty != Ty::Char {
            return Err(format!("{id} needs a char"));
        }
        let mut init = vec![];
        let x = scope.save(value.array_view(Ty::U32), &mut init);
        let mut body = vec![];
        let offset = if let Some(index) = nth {
            scope.expr(index, Some(&Ty::U32))?
        } else {
            num(0)
        };
        let pos = Local::new(scope, offset, &mut init);
        let index = |n: &Expr| {
            if reverse {
                calc("-", calc("-", n.clone(), num(1)), pos.get())
            } else {
                pos.get()
            }
        };
        let (out, n, max) = if id.starts_with("to_") {
            let table = if id == "to_uppercase" {
                Unicode::Upper
            } else {
                Unicode::Lower
            };
            let length = scope.save(mapping(&x, table, 3), &mut init);
            let i = scope.save(index(&length), &mut body);
            let at = |slot| mapping(&x, table, slot);
            let value = select(
                compare("==", i.clone(), num(0)),
                at(0),
                select(compare("==", i, num(1)), at(1), at(2)),
            );
            (value.array_view(Ty::Char), length, 3)
        } else {
            let escape = Escape::new(scope, &x, &id, None, &mut init);
            let length = escape.length.clone();
            (escape.at(scope, index(&length), &mut body), length, 10)
        };
        Ok(Self {
            init,
            test: compare("<", pos.get(), n.clone()),
            body,
            advance: pos.set(calc("+", pos.get(), num(1))),
            size: Some(Size::Exact(n)),
            limit: limit.or(Some(max)),
            item: Some(out),
            place: None,
            depth: 0,
        })
    }
}

pub(super) fn decoder(c: &syn::ExprCall) -> bool {
    matches!(
        path(&c.func).as_deref(),
        Ok("char::decode_utf16" | "core::char::decode_utf16" | "std::char::decode_utf16")
    )
}

impl Traversal {
    pub(super) fn decode_units(
        scope: &mut Scope<'_>,
        c: &syn::ExprCall,
        limit: Option<u32>,
        reverse: bool,
    ) -> Res<Self> {
        count("decode_utf16", c.args.len(), 1)?;
        if reverse {
            return Err("decode_utf16 is a forward iterator".into());
        }
        let source = &c.args[0];
        let input = Pipeline::parse(scope, source)
            .unwrap_or(Pipeline {
                source,
                fallible: false,
                by_ref: None,
                adapters: vec![],
            })
            .start(scope, limit, false, None)?;
        let limit = limit.or(input.limit);
        let size = input.size.clone().map(|s| {
            if let Size::Exact(n) = s {
                Size::Between(calc(">>", n.clone(), num(1)), n)
            } else {
                Size::Unknown
            }
        });
        let mut init = vec![];
        let unit = input.pull(scope, &mut init, limit)?;
        if unit.value.ty != Ty::U16 {
            return Err("decode_utf16 expects u16 items".into());
        }
        let leftover = Local::new(scope, pull::flag(false), &mut init);
        let test = select(leftover.get(), pull::flag(true), unit.ready.clone());
        let mut body = leftover.set(pull::flag(false));
        let word = unit.value.array_view(Ty::U32);
        let x = scope.save(word.clone(), &mut body);
        let high = chars::between(&x, 0xd800, 0xdbff);
        let got = scope.save(select(high, unit.ready, pull::flag(false)), &mut body);
        let pair = scope.save(
            select(
                got.clone(),
                chars::between(&word, 0xdc00, 0xdfff),
                pull::flag(false),
            ),
            &mut body,
        );
        // Do not lose a non-low second code unit. It may be a new
        // leading surrogate and belongs to the following pull.
        body.extend(leftover.set(select(pair.clone(), pull::flag(false), got)));
        let scalar = calc(
            "+",
            num(0x10000),
            calc(
                "|",
                calc("<<", calc("&", x.clone(), num(1023)), num(10)),
                calc("&", word, num(1023)),
            ),
        );
        let ty = Ty::LocalResult(Box::new(Ty::Char), Box::new(Ty::Surrogate));
        let single = select(
            chars::between(&x, 0xd800, 0xdfff),
            outcomes::absent(Some(x.clone().array_view(Ty::Surrogate)), &ty),
            outcomes::wrap(x.array_view(Ty::Char), &ty),
        );
        let item = select(
            pair,
            outcomes::wrap(scalar.array_view(Ty::Char), &ty),
            single,
        );
        Ok(Self {
            init,
            test,
            body,
            advance: vec![],
            item: Some(item),
            size,
            limit,
            place: None,
            depth: unit.depth,
        })
    }
}

// No callback, state or traps can hide between the characters of one
// scalar expansion. Seek directly even for a very large index.
impl Scope<'_> {
    pub(super) fn scalar_terminal(
        &mut self,
        p: &Pipeline<'_>,
        end: &MethodCall,
    ) -> Res<Option<Expr>> {
        let E::MethodCall(start) = p.source else {
            return Ok(None);
        };
        if !source(start)
            || !end.attrs.is_empty()
            || end.turbofish.is_some()
            || !p
                .adapters
                .iter()
                .all(|m| m.method == "rev" && m.args.is_empty() && m.turbofish.is_none())
        {
            return Ok(None);
        }
        let name = end.method.to_string();
        let id = name.as_str();
        let nth = matches!(id, "nth" | "nth_back");
        if !nth && !matches!(id, "next" | "next_back" | "last" | "count") {
            return Ok(None);
        }
        count(id, end.args.len(), usize::from(nth))?;
        let reverse =
            matches!(id, "last" | "next_back" | "nth_back") ^ !p.adapters.len().is_multiple_of(2);
        let v = self.expr(&start.receiver, None)?;
        let kind = start.method.to_string();
        if matches!(v.ty, Ty::Text(_)) && kind.starts_with("escape_") {
            if !p.adapters.is_empty() || matches!(id, "next_back" | "nth_back") {
                return Err(format!("str::{kind} is a forward iterator"));
            }
            count(&kind, start.args.len(), 0)?;
            if start.turbofish.is_some() {
                return Err("escape a string without type arguments".into());
            }
            return self.text_escape(v, &kind, end).map(Some);
        }
        let walk = Traversal::character(self, start, v, None, reverse, end.args.first())?;
        let output = if id == "count" {
            Size::length(&walk.size, self)?
        } else {
            let value = pattern::append(walk.body, terminal::some(walk.item.unwrap()));
            select(walk.test, value, terminal::none(&Ty::Char, self.defs)?)
        };
        Ok(Some(pattern::append(walk.init, output)))
    }
}
