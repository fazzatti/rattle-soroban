//! Rust's arithmetic tuple structs keep a normal integer representation.
//! Unwrap operands once, then use the primitive operation with the same
//! overflow semantics and put the wrapper back only on same-type results.
use super::*;

struct Member {
    owner: &'static str,
    word: Option<Ty>,
    method: String,
}

pub(super) fn ty(owner: &str, word: Ty) -> Ty {
    if owner == "Wrapping" {
        Ty::Wrapping(Box::new(word))
    } else {
        Ty::Saturating(Box::new(word))
    }
}

pub(super) fn raw(x: Expr) -> Expr {
    let t = x.ty.arithmetic_wrapper().unwrap().1.clone();
    x.array_view(t)
}

pub(super) fn bare(e: &E) -> bool {
    matches!(e,E::Call(c) if matches!(&*c.func, E::Path(p) if p.path.is_ident("Wrapping")||p.path.is_ident("Saturating"))
        && c.args.len()==1 && inference::flexible(&c.args[0]))
}

pub(super) fn binding<'a>(t: &Ty, p: &'a syn::PatTupleStruct) -> Res<&'a syn::Pat> {
    let (owner, _) = t.arithmetic_wrapper().unwrap();
    if !p.path.is_ident(owner) {
        return Err(format!("expected a {owner} tuple pattern"));
    }
    count(owner, p.elems.len(), 1)?;
    Ok(&p.elems[0])
}

impl Member {
    fn construct(&self, value: Expr) -> Res<Expr> {
        if !value.ty.primitive() || self.word.as_ref().is_some_and(|t| t != &value.ty) {
            return Err(format!(
                "{} needs a matching Rust primitive integer",
                self.owner
            ));
        }
        let t = ty(self.owner, value.ty.clone());
        Ok(value.array_view(t))
    }

    fn typed(&self) -> Res<Ty> {
        self.word
            .clone()
            .map(|t| ty(self.owner, t))
            .ok_or_else(|| format!("supply the primitive type of {}", self.owner))
    }

    fn constant(&self) -> Res<Expr> {
        let t = self.typed()?;
        let (_, word) = t.arithmetic_wrapper().unwrap();
        let value = match (self.owner, self.method.as_str()) {
            ("Saturating", "BITS") => return Ok(Expr::literal(Ty::U32, word.integer().unwrap().0)),
            ("Saturating", "MIN") => word.bounds().0,
            ("Saturating", "MAX") => word.bounds().1,
            _ => {
                return Err(format!(
                    "unknown stable {} constant {}",
                    self.owner, self.method
                ))
            }
        };
        Ok(Expr::literal(word.clone(), value).array_view(t))
    }

    fn receiver(&self, value: &Expr) -> Res<()> {
        if !value.ty.arithmetic_wrapper().is_some_and(|(owner, t)| {
            owner == self.owner && self.word.as_ref().is_none_or(|v| v == t)
        }) {
            return Err(format!("expected a matching {} receiver", self.owner));
        }
        Ok(())
    }

    // The target is always little endian. from_be and to_be are the
    // same byte permutation, from_le and to_le are both identities.
    fn method(&self) -> &str {
        match (self.owner, self.method.as_str()) {
            ("Saturating", "from_be") => "to_be",
            ("Saturating", "from_le") => "to_le",
            (_, name) => name,
        }
    }
}

impl Scope<'_> {
    // A .0 projection can supply the type of an unsuffixed payload.
    // Only propagate through an undecided constructor or local binding.
    pub(super) fn field_word(&self, base: &E, hint: Option<&Ty>) -> Option<Ty> {
        let word = hint.filter(|t| t.primitive())?;
        match base {
            E::Paren(p) => self.field_word(&p.expr, hint),
            E::Unary(u) => self.field_word(&u.expr, hint),
            E::Binary(b) if bare(&b.left) && bare(&b.right) => self.field_word(&b.left, hint),
            E::Call(c) if bare(base) => {
                let name = path(&c.func).ok()?;
                if self.defs.types.contains_key(&name) || self.defs.functions.contains_key(&name) {
                    return None;
                }
                Some(ty(&name, word.clone()))
            }
            _ if self.undecided(base) => {
                let t = self.receiver_type(base)?;
                let (owner, _) = t.arithmetic_wrapper()?;
                Some(ty(owner, word.clone()))
            }
            _ => None,
        }
    }

    pub(super) fn word_receiver(
        &self,
        m: &syn::ExprMethodCall,
        id: &str,
        hint: Option<&Ty>,
    ) -> Option<Ty> {
        let recv = &m.receiver;
        if id == "get"
            && (nonzero::bare(recv)
                || self.undecided(recv) && matches!(self.receiver_type(recv), Some(Ty::NonZero(_))))
        {
            return hint
                .filter(|t| t.primitive())
                .map(|t| Ty::NonZero(Box::new(t.clone())));
        }
        if !matches!(
            id,
            "cmp"
                | "partial_cmp"
                | "min"
                | "max"
                | "clamp"
                | "eq"
                | "ne"
                | "lt"
                | "le"
                | "gt"
                | "ge"
        ) || !(self.undecided(recv) || bare(recv) || nonzero::bare(recv))
        {
            return None;
        }
        let wrapped = |t: &Ty| t.arithmetic_wrapper().is_some() || matches!(t, Ty::NonZero(_));
        hint.filter(|t| wrapped(t)).cloned().or_else(|| {
            m.args
                .iter()
                .find_map(|x| self.receiver_type(x).filter(wrapped))
        })
    }

    fn wrapper_member(&self, expr: &E, hint: Option<&Ty>) -> Res<Option<Member>> {
        let E::Path(p) = expr else { return Ok(None) };
        if p.qself.is_some() || p.path.segments.len() > 2 {
            return Ok(None);
        }
        let first = &p.path.segments[0];
        let name = first.ident.to_string();
        if self.defs.types.contains_key(&name) || self.defs.functions.contains_key(&name) {
            return Ok(None);
        }
        let method = if p.path.segments.len() == 2 {
            let id = &p.path.segments[1];
            if !id.arguments.is_none() {
                return Ok(None);
            }
            id.ident.to_string()
        } else {
            String::new()
        };
        let direct = match name.as_str() {
            "Saturating" => Some("Saturating"),
            "Wrapping" => Some("Wrapping"),
            _ => None,
        };
        let (owner, word) = if let Some(owner) = direct.filter(|_| first.arguments.is_none()) {
            let word = hint
                .and_then(Ty::arithmetic_wrapper)
                .filter(|(id, _)| *id == owner)
                .map(|(_, t)| t.clone());
            (owner, word)
        } else if direct.is_some()
            || (!method.is_empty()
                && (self.defs.names.aliases.contains_key(&name)
                    || self.defs.names.parameterized.contains_key(&name)))
        {
            let source = if method.is_empty() {
                syn::Type::Path(syn::TypePath {
                    qself: None,
                    path: p.path.clone(),
                })
            } else {
                conversions::owner(&p.path)
            };
            let target = self.defs.names.parse(&source)?;
            let Some((owner, word)) = target.arithmetic_wrapper() else {
                return Ok(None);
            };
            (owner, Some(word.clone()))
        } else {
            return Ok(None);
        };
        Ok(Some(Member {
            owner,
            word,
            method,
        }))
    }

    pub(super) fn wrapper_path(
        &mut self,
        expr: &E,
        input: Option<&syn::punctuated::Punctuated<E, syn::Token![,]>>,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(member) = self.wrapper_member(expr, hint)? else {
            return Ok(None);
        };
        let Some(args) = input else {
            return member.constant().map(Some);
        };
        if member.method.is_empty() {
            count(member.owner, args.len(), 1)?;
            let v = self.expression(&args[0], member.word.as_ref())?;
            if let Some(t) = &member.word {
                self.inference.constrain(&v, t);
            }
            return member.construct(v).map(Some);
        }
        if member.method == "default" {
            count("default", args.len(), 0)?;
            return self.defs.default_value(&member.typed()?).map(Some);
        }
        let mut args = args.iter();
        let first = args
            .next()
            .ok_or("expected an arithmetic wrapper argument")?;
        let expected = member.word.clone().map(|t| ty(member.owner, t));
        let v = self.expr(first, expected.as_ref())?;
        member.receiver(&v)?;
        self.method(v, member.method(), args.collect(), hint)
            .map(Some)
    }

    pub(super) fn wrapper_callback(
        &mut self,
        expr: &E,
        values: &[Expr],
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(member) = self.wrapper_member(expr, hint)? else {
            return Ok(None);
        };
        count(member.owner, values.len(), 1)?;
        let v = values[0].clone();
        let result = if member.method.is_empty() {
            member.construct(v)?
        } else {
            member.receiver(&v)?;
            self.word_method(v, member.method(), vec![])?
        };
        match hint {
            Some(t) => result.expect(t).map(Some),
            None => Ok(Some(result)),
        }
    }

    pub(super) fn word_method(&mut self, v: Expr, id: &str, args: Args) -> Res<Expr> {
        let wrapper = v.ty.clone();
        let (owner, word) = wrapper.arithmetic_wrapper().unwrap();
        let signed = word.integer().unwrap().1;
        let x = raw(v);
        let method = match (owner, id, args.as_slice()) {
            (_, "reverse_bits", []) => id,
            ("Saturating", "swap_bytes" | "to_be" | "to_le", []) => id,
            ("Saturating", "rotate_left" | "rotate_right", [_]) => id,
            ("Saturating", "pow", [_]) => "saturating_pow",
            ("Saturating", "abs", []) if signed => "saturating_abs",
            ("Saturating", "signum", []) if signed => id,
            (
                "Saturating",
                "leading_zeros" | "trailing_zeros" | "count_ones" | "count_zeros",
                [],
            ) => return self.method(x, id, args, None),
            ("Saturating", "is_negative" | "is_positive", []) if signed => {
                return self.method(x, id, args, None)
            }
            ("Saturating", "is_power_of_two", []) if !signed => {
                return self.method(x, id, args, None)
            }
            _ => {
                return Err(format!(
                    "unsupported stable {owner} method {id} for {word:?}"
                ))
            }
        };
        self.method(x, method, args, None)
            .map(|value| value.array_view(wrapper))
    }

    pub(super) fn wrapper_neg(&mut self, v: Expr) -> Res<Expr> {
        let t = v.ty.clone();
        let (owner, word) = t.arithmetic_wrapper().unwrap();
        let method = if owner == "Wrapping" {
            "wrapping_neg"
        } else if word.integer().unwrap().1 {
            "saturating_neg"
        } else {
            return Err("Saturating negation needs a signed integer".into());
        };
        self.method(raw(v), method, vec![], None)
            .map(|value| value.array_view(t))
    }

    pub(super) fn wrapper_rhs(&mut self, e: &E, expected: &Ty) -> Res<Expr> {
        let (_, word) = expected.arithmetic_wrapper().unwrap();
        // Unlike binary operator impls the assignment impls also accept
        // a primitive RHS. An untyped literal denotes that primitive.
        let value = match e {
            E::Paren(p) => return self.wrapper_rhs(&p.expr, expected),
            E::Reference(r) if r.mutability.is_none() => {
                return self.wrapper_rhs(&r.expr, expected)
            }
            _ if inference::flexible(e) => self.expression(e, Some(word))?,
            _ if bare(e) => self.expression(e, Some(expected))?,
            _ => self.expr(e, None)?,
        };
        if value.ty.primitive() {
            self.inference.constrain(&value, word);
            if value.ty != *word {
                return Err(format!("expected {word:?}, got {:?}", value.ty));
            }
            Ok(value.array_view(expected.clone()))
        } else {
            self.inference.constrain(&value, expected);
            value.expect(expected)
        }
    }

    // Ordinary comparisons return a boolean, min and max retain their
    // wrapper. Comparisons use signed or unsigned primitive order.
    pub(super) fn wrapper_compare(&self, op: &str, left: Expr, right: Expr) -> Res<Expr> {
        let t = left.ty.clone();
        let right = right.expect(&t)?;
        let v = self.arithmetic(op, raw(left), raw(right))?;
        Ok(if v.ty == Ty::Bool { v } else { v.array_view(t) })
    }

    pub(super) fn wrapper_op(&mut self, op: &str, left: Expr, right: Expr) -> Res<Expr> {
        let t = left.ty.clone();
        let (owner, _) = t.arithmetic_wrapper().unwrap();
        let mode = if owner == "Wrapping" {
            "wrapping"
        } else {
            "saturating"
        };
        if matches!(op, "<<" | ">>") {
            if owner == "Saturating" {
                return Err("Saturating does not implement shifts".into());
            }
            let name = if op == "<<" { "shl" } else { "shr" };
            return self
                .primitive_op(&raw(left), right.expect(&Ty::U32)?, mode, name, op)
                .map(|x| x.array_view(t));
        }
        let right = right.expect(&t)?;
        let x = raw(left);
        let y = raw(right);
        let value = match op {
            "+" => self.primitive_op(&x, y, mode, "add", op)?,
            "-" => self.primitive_op(&x, y, mode, "sub", op)?,
            "*" => self.primitive_op(&x, y, mode, "mul", op)?,
            "/" => self.primitive_div(&x, y, mode, "div", op)?,
            "%" if owner == "Wrapping" => self.primitive_div(&x, y, mode, "rem", op)?,
            // Saturating implements Rem using primitive remainder, so
            // MIN % -1 retains Rust's trap unlike Wrapping::rem.
            _ => self.arithmetic(op, x, y)?,
        };
        Ok(if value.ty == Ty::Bool {
            value
        } else {
            value.array_view(t)
        })
    }
}
