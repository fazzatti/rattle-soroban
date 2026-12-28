//! Rust's ASCII operations on a single byte. The input is evaluated
//! once, even for predicates with disjoint ranges and escape sequences.
use super::*;

fn byte(n: u8) -> Expr {
    Expr::literal(Ty::U8, n)
}

fn calc(op: &str, x: Expr, y: Expr) -> Expr {
    let ty = if matches!(op, "<" | "<=" | "==" | ">=") {
        Ty::Bool
    } else {
        Ty::U8
    };
    Expr::call(Op::Arithmetic(op.into()), vec![x, y], ty)
}

fn ascii(op: AsciiOp, args: Vec<Expr>) -> Expr {
    let out = match op {
        AsciiOp::ToLower | AsciiOp::ToUpper => Ty::U8,
        AsciiOp::EscapeWidth => Ty::U32,
        _ => Ty::Bool,
    };
    Expr::call(Op::Bits(BitOp::Ascii(op)), args, out)
}

pub(in super::super) fn equal_ignore_case(left: Expr, right: Expr) -> Expr {
    ascii(AsciiOp::EqualIgnoreCase, vec![left, right])
}

fn hex_digit(x: Expr) -> Expr {
    // Both candidate sums fit even before selecting the correct one.
    let ascii = select(calc("<", x.clone(), byte(10)), byte(b'0'), byte(b'a' - 10));
    calc("+", ascii, x)
}

impl Scope<'_> {
    pub(in super::super) fn ascii_method(
        &mut self,
        receiver: &Expr,
        id: &str,
        args: &[&E],
    ) -> Res<Option<Expr>> {
        use AsciiOp::*;
        // Expr::call evaluates each argument once in source order. Keep
        // the receiver on the operand stack while evaluating the RHS.
        let op = match (id, args) {
            ("is_ascii", []) => IsAscii,
            ("is_ascii_lowercase", []) => IsLowercase,
            ("is_ascii_uppercase", []) => IsUppercase,
            ("is_ascii_alphabetic", []) => IsAlphabetic,
            ("is_ascii_alphanumeric", []) => IsAlphanumeric,
            ("is_ascii_digit", []) => IsDigit,
            ("is_ascii_hexdigit", []) => IsHexDigit,
            ("is_ascii_graphic", []) => IsGraphic,
            ("is_ascii_punctuation", []) => IsPunctuation,
            ("is_ascii_control", []) => IsControl,
            ("is_ascii_whitespace", []) => IsWhitespace,
            ("to_ascii_lowercase", []) => ToLower,
            ("to_ascii_uppercase", []) => ToUpper,
            ("eq_ignore_ascii_case", [other]) => {
                let y = self.expr(other, Some(&Ty::U8))?;
                return Ok(Some(equal_ignore_case(receiver.clone(), y)));
            }
            _ => return Ok(None),
        };
        Ok(Some(ascii(op, vec![receiver.clone()])))
    }

    pub(in super::super) fn escaped_byte(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Expr>> {
        let E::MethodCall(escape) = m.receiver.as_ref() else {
            return Ok(None);
        };
        if escape.method != "escape_ascii" {
            return Ok(None);
        }
        count("escape_ascii", escape.args.len(), 0)?;
        let name = m.method.to_string();
        let id = name.as_str();
        // Keep the direct one-byte fast path for scalar terminals.
        // Slice sources and composed iterators use the normal traversal.
        let direct = match borrows::strip(&escape.receiver) {
            E::Lit(syn::ExprLit {
                lit: syn::Lit::Byte(_) | syn::Lit::Int(_),
                ..
            }) => true,
            E::Path(_) => path(&escape.receiver)
                .ok()
                .and_then(|key| self.names.get(&key))
                .is_some_and(|&(i, _)| self.locals[i as usize].primitive()),
            E::Cast(c) => matches!(&*c.ty,syn::Type::Path(p) if p.path.is_ident("u8")),
            _ => false,
        };
        if !direct || !matches!(id, "count" | "len" | "nth" | "last" | "next" | "next_back") {
            return Ok(None);
        }
        count(id, m.args.len(), usize::from(id == "nth"))?;
        let input = self.expr(&escape.receiver, Some(&Ty::U8))?;
        if matches!(id, "count" | "len") {
            return Ok(Some(escape_width(input)));
        }
        let mut code = vec![];
        let x = self.save(input, &mut code);
        let size = escape_width(x.clone());
        let word = |n| Expr::literal(Ty::U32, n);
        let n = self.save(size, &mut code);
        let index = match id {
            "next_back" | "last" => self.arithmetic("-", n.clone(), word(1))?,
            "nth" => self.expr(&m.args[0], Some(&Ty::U32))?,
            _ => word(0),
        };
        let i = self.save(index, &mut code);
        let item = escape_item(x, n.clone(), i.clone());
        Ok(Some(prefix(code, optional(calc("<", i, n), item))))
    }
}

pub(in super::super) fn escape_width(x: Expr) -> Expr {
    ascii(AsciiOp::EscapeWidth, vec![x])
}

pub(in super::super) fn escape_item(x: Expr, n: Expr, i: Expr) -> Expr {
    let word = |n| Expr::literal(Ty::U32, n);
    let eq = |x: &Expr, n| calc("==", x.clone(), word(n));
    let mut letter = x.clone();
    for (a, b) in [(b'\t', b't'), (b'\r', b'r'), (b'\n', b'n')] {
        letter = select(calc("==", x.clone(), byte(a)), byte(b), letter);
    }
    let high = hex_digit(calc(">>", x.clone(), word(4)));
    let low = hex_digit(calc("&", x.clone(), byte(15)));
    let second = select(eq(&n, 2), letter, byte(b'x'));
    let first = select(eq(&n, 1), x, byte(b'\\'));
    select(
        eq(&i, 0),
        first,
        select(eq(&i, 1), second, select(eq(&i, 2), high, low)),
    )
}
