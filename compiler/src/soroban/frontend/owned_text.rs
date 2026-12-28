//! alloc::string::String owns UTF-8 bytes. The SDK String has its own
//! object type. Read-only str operations borrow the bytes directly.
use super::*;
use calls::host_expr;
use expr::select;
use numbers::prefix;
use slices::{assign, calc, compare, num, require};

mod case;
mod edit;
mod encoding;
mod replace;
mod traverse;

pub(super) fn view(v: Expr) -> Expr {
    if v.ty.string_storage() {
        // A freshly constructed copy still has its source bound. Never
        // reuse that bound across local bindings: subsequent edits may
        // have grown the allocation.
        let cap = match v.code.last() {
            Some(Step::Call(c)) if c.op == Op::Representation => match c.args[0] {
                Ty::Text(n) | Ty::Slice(_, n) | Ty::Array(_, n) => n,
                _ => u32::MAX,
            },
            _ => u32::MAX,
        };
        v.array_view(Ty::Text(cap))
    } else {
        v
    }
}

fn owned(v: Expr) -> Expr {
    v.array_view(Ty::OwnedText)
}

fn slice(v: Expr) -> Res<Expr> {
    text::data(view(v))
}

pub(super) fn join(a: Expr, b: Expr) -> Expr {
    let bytes = |v: Expr| {
        if v.ty == Ty::Bytes {
            v
        } else {
            v.array_view(Ty::Bytes)
        }
    };
    owned(host_expr(
        "bytes_append",
        vec![bytes(a), bytes(b)],
        Ty::Bytes,
    ))
}

pub(super) fn updates(id: &str) -> bool {
    matches!(
        id,
        "push"
            | "push_str"
            | "clear"
            | "retain"
            | "replace_range"
            | "remove"
            | "pop"
            | "insert"
            | "insert_str"
            | "extend_from_within"
            | "truncate"
            | "split_off"
            | "make_ascii_lowercase"
            | "make_ascii_uppercase"
            | "reserve"
            | "reserve_exact"
            | "try_reserve"
            | "try_reserve_exact"
            | "shrink_to"
            | "shrink_to_fit"
    )
}

impl Scope<'_> {
    fn scalar_string(&mut self, c: Expr, code: &mut Code) -> Expr {
        if let [Step::Call(Call {
            op: Op::Literal(n), ..
        }), Step::Call(Call {
            op: Op::Representation,
            ..
        })] = c.code.as_slice()
        {
            let scalar = n
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .expect("a typed char is a scalar");
            return owned(text::literal(scalar.encode_utf8(&mut [0; 4])));
        }
        let x = self.save(c.array_view(Ty::U32), code);
        let n = self.save(chars::width(&x), code);
        let bytes = chars::utf8(&x, &n);
        owned(slices::segment(&bytes, num(0), n))
    }

    pub(super) fn text_case_copy(&mut self, receiver: Expr, m: &syn::ExprMethodCall) -> Res<Expr> {
        count(&m.method.to_string(), m.args.len(), 0)?;
        let mut code = vec![];
        let slot = self.locals.len() as u32;
        let src = self.save(slice(receiver)?, &mut code);
        if m.method == "to_uppercase" || m.method == "to_lowercase" {
            return self.map_unicode(
                src,
                m.method == "to_uppercase",
                expr::loop_bound(&m.attrs)?,
                code,
            );
        }
        let changed = self.change_case(&src, slot, m, &mut code)?;
        Ok(prefix(code, owned(changed)))
    }

    pub(super) fn own_value(&mut self, v: Expr) -> Res<Expr> {
        match v.ty {
            Ty::OwnedText => Ok(v.array_view(Ty::OwnedText)),
            Ty::Text(_) | Ty::BoxedText | Ty::CowText => Ok(owned(v)),
            Ty::Char => {
                let mut code = vec![];
                let value = self.scalar_string(v, &mut code);
                Ok(prefix(code, value))
            }
            Ty::Bool => Ok(select(
                v,
                owned(text::literal("true")),
                owned(text::literal("false")),
            )),
            _ => Err("construct an owned string from UTF-8 text or a character".into()),
        }
    }

    // From and Into transfer an owned allocation. From<&String> is a
    // copy, unlike From<String>. Display-based ToString has wider input
    // types and never consumes its receiver.
    pub(super) fn convert_string(&mut self, source: &E, value: Expr) -> Res<Expr> {
        let borrowed = self.reference_depth(source) > 0;
        match value.ty {
            Ty::Text(_) => {}
            Ty::OwnedText if borrowed => {}
            Ty::Char if !borrowed => {}
            Ty::OwnedText | Ty::BoxedText | Ty::CowText if !borrowed => {
                self.consume_text(source)?
            }
            _ => return Err("String::from expects UTF-8 text or a character".into()),
        }
        self.own_value(value)
    }

    pub(super) fn string_rhs(&mut self, e: &E) -> Res<Expr> {
        let value = self.expr(e, None)?;
        if !(matches!(value.ty, Ty::Text(_))
            || value.ty.string_storage() && self.reference_depth(e) > 0)
        {
            return Err("String concatenation expects &str".into());
        }
        Ok(view(value))
    }

    pub(super) fn consume_text(&mut self, expr: &E) -> Res<()> {
        if matches!(borrows::strip(expr), E::Reference(_)) {
            return Err("cannot move an allocation out of a borrowed expression".into());
        }
        if let Some(&(slot, _)) = path(borrows::strip(expr))
            .ok()
            .as_ref()
            .and_then(|name| self.names.get(name))
        {
            return self.consume_allocation(slot);
        }
        Ok(())
    }

    pub(super) fn owned_call(&mut self, c: &syn::ExprCall, hint: Option<&Ty>) -> Res<Option<Expr>> {
        let E::Path(p) = &*c.func else {
            return Ok(None);
        };
        let seg = &p.path.segments;
        if seg.len() == 2 && seg[0].ident == "ToString" && seg[1].ident == "to_string" {
            count("to_string", c.args.len(), 1)?;
            let v = self.expr(&c.args[0], None)?;
            return self.own_value(v).map(Some);
        }
        if p.qself.is_some()
            || !types::alloc_string(&p.path)
            || seg.len() != 4
            || !seg[3].arguments.is_none()
        {
            return Ok(None);
        }
        let name = seg[3].ident.to_string();
        let args = c.args.iter().collect::<Args>();
        Ok(Some(match (name.as_str(), args.as_slice()) {
            ("new" | "default", []) => owned(heap::empty(&Ty::U8)),
            ("with_capacity", [n]) => owned(self.with_capacity(&Ty::U8, n)?),
            ("from", [source]) => {
                let v = self.expr(source, None)?;
                self.convert_string(source, v)?
            }
            ("from_utf8" | "from_utf8_lossy" | "from_utf16" | "from_utf16_lossy", [source]) => self
                .string_decode(
                    source,
                    name.starts_with("from_utf8"),
                    name.ends_with("_lossy"),
                    expr::loop_bound(&c.attrs)?,
                )?,
            ("from_raw_parts" | "from_utf8_unchecked", _) => {
                return Err("unsafe string constructors are unsupported".into())
            }
            (_, [first, rest @ ..])
                if !matches!(name.as_str(), "new" | "default" | "from" | "with_capacity") =>
            {
                let receiver = self.expr(first, Some(&Ty::OwnedText))?;
                if matches!(name.as_str(), "into_bytes" | "into_boxed_str") {
                    self.consume_text(first)?;
                }
                self.method(receiver, &name, rest.to_vec(), hint)?
            }
            _ => {
                return Err(format!(
                    "unsupported alloc::string::String constructor {name}"
                ))
            }
        }))
    }

    pub(super) fn owned_method(
        &mut self,
        v: Expr,
        id: &str,
        args: Args,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        if v.ty == Ty::FromUtf8Error {
            count(id, args.len(), 0)?;
            let get = |i: &str, t| Expr::call(Op::Field(i.into()), vec![v.clone()], t);
            return Ok(match id {
                "as_bytes" => {
                    get("0", heap::ty(&Ty::U8)).array_view(Ty::Slice(Box::new(Ty::U8), u32::MAX))
                }
                "into_bytes" => get("0", heap::ty(&Ty::U8)),
                "utf8_error" => get("1", Ty::Utf8Error),
                _ => return Err(format!("unsupported FromUtf8Error method {id}")),
            });
        }
        match (id, args.as_slice()) {
            ("as_str", []) if v.ty == Ty::OwnedText => Ok(view(v)),
            ("into_bytes", []) if v.ty == Ty::OwnedText => Ok(v.array_view(heap::ty(&Ty::U8))),
            ("into_boxed_str", []) if v.ty == Ty::OwnedText => Ok(v.array_view(Ty::BoxedText)),
            ("into_string", []) if v.ty == Ty::BoxedText => Ok(owned(v)),
            ("into_owned", []) if v.ty == Ty::CowText => Ok(owned(v)),
            ("as_ref", []) if v.ty == Ty::CowText => Ok(view(v)),
            ("as_mut_vec", _) => Err("unsafe String byte mutation is unsupported".into()),
            ("as_mut_str", []) => Err("bind as_mut_str() on a mutable local String".into()),
            _ => self.text_method(view(v), id, args, hint),
        }
    }
}
