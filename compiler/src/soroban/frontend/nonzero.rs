//! NonZero<T> is a private refinement of a primitive word. No new tag
//! enters the SDK. A constructor either checks the word or receives it
//! from an operation whose successful result is necessarily nonzero.
use super::*;
use expr::select;
use slices::compare;
use types::ConversionKind;

struct Member {
    primitive: Option<Ty>,
    method: String,
}

pub(super) fn bare(e: &E) -> bool {
    matches!(e, E::MethodCall(m)
        if (m.method == "unwrap" || m.method == "expect")
            && matches!(&*m.receiver, E::Call(c)
                if path(&c.func).as_deref() == Ok("NonZero::new")
                    && c.args.len() == 1 && expr::bare(&c.args[0])))
}

fn mark(value: Expr) -> Expr {
    let ty = Ty::NonZero(Box::new(value.ty.clone()));
    value.array_view(ty)
}

fn inner(ty: &Ty) -> Option<&Ty> {
    if let Ty::NonZero(t) = ty {
        Some(t)
    } else {
        None
    }
}

fn raw(value: Expr) -> Expr {
    match value.ty.clone() {
        Ty::NonZero(t) => value.array_view(*t),
        _ => value,
    }
}

fn wide_enough(from: &Ty, to: &Ty) -> bool {
    let (a, signed) = from.integer().unwrap();
    let (b, target_signed) = to.integer().unwrap();
    if signed == target_signed {
        a <= b
    } else {
        !signed && a < b
    }
}

fn endpoint(t: Ty, what: &str) -> Res<Expr> {
    let (bits, signed) = t.integer().unwrap();
    let n = match what {
        "BITS" => return Ok(Expr::literal(Ty::U32, bits)),
        "MIN" if !signed => "1".to_owned(),
        "MIN" => t.bounds().0,
        "MAX" => t.bounds().1,
        _ => return Err(format!("unknown NonZero constant {what}")),
    };
    Ok(mark(Expr::literal(t, n)))
}

impl Scope<'_> {
    // NonZero::new can infer T from its input. The suffixed types and
    // aliases specify T, even for an unsuffixed integer literal.
    fn nonzero_member(&self, expr: &E, hint: Option<&Ty>) -> Res<Option<Member>> {
        let E::Path(p) = expr else { return Ok(None) };
        if p.qself.is_some() || p.path.segments.len() != 2 {
            return Ok(None);
        }
        let owner = &p.path.segments[0];
        let id = &p.path.segments[1];
        let name = owner.ident.to_string();
        if !id.arguments.is_none() || self.defs.types.contains_key(&name) {
            return Ok(None);
        }
        let inferred = owner.arguments.is_none() && name == "NonZero";
        let primitive = if inferred {
            let ty = hint.map(|ty| outcomes::parts(ty).map_or(ty, |(t, _)| t));
            ty.and_then(inner).cloned()
        } else if name == "NonZero"
            || Ty::nonzero_alias(&name).is_some()
            || self.defs.names.aliases.contains_key(&name)
            || self.defs.names.parameterized.contains_key(&name)
        {
            let ty = self.defs.names.parse(&conversions::owner(&p.path))?;
            let Ty::NonZero(t) = ty else { return Ok(None) };
            Some(*t)
        } else {
            return Ok(None);
        };
        Ok(Some(Member {
            primitive,
            method: id.ident.to_string(),
        }))
    }

    pub(super) fn nonzero_path(
        &mut self,
        expr: &E,
        input: Option<&syn::punctuated::Punctuated<E, syn::Token![,]>>,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(Member { primitive, method }) = self.nonzero_member(expr, hint)? else {
            return Ok(None);
        };
        let need = || "specify the integer type, e.g. NonZero::<u32>".to_owned();
        let Some(args) = input else {
            return endpoint(primitive.ok_or_else(need)?, &method).map(Some);
        };
        match method.as_str() {
            "from_mut" | "from_mut_unchecked" => Err("mutable NonZero views are unsupported. \
                 Use NonZero::new and assign a checked replacement"
                .into()),
            "new_unchecked" | "unchecked_mul" | "unchecked_add" => {
                Err("unsafe NonZero operations are unsupported".into())
            }
            "new" | "try_from" | "from" => {
                count(&method, args.len(), 1)?;
                let arg = &args[0];
                let expected = if method == "new" || expr::bare(arg) {
                    primitive.as_ref()
                } else {
                    None
                };
                // Avoid the SDK-specific u8 -> U32Val coercion. Rust
                // constructors need the exact primitive integer width.
                let v = self.expression(arg, expected)?;
                if let Some(t) = expected {
                    self.inference.constrain(&v, t);
                }
                self.nonzero_construct(&method, primitive, v).map(Some)
            }
            "from_str" => {
                count("from_str", args.len(), 1)?;
                let t = Ty::NonZero(Box::new(primitive.ok_or_else(need)?));
                let input = self.expr(&args[0], None)?;
                self.parse_text(input, Some(&t)).map(Some)
            }
            _ => {
                let mut args = args.iter();
                let first = args.next().ok_or("expected a NonZero receiver")?;
                let t = primitive.map(|t| Ty::NonZero(Box::new(t)));
                let v = self.expr(first, t.as_ref())?;
                if inner(&v.ty).is_none() {
                    return Err("expected a NonZero receiver".into());
                }
                self.method(v, &method, args.collect(), hint).map(Some)
            }
        }
    }

    fn nonzero_construct(&mut self, method: &str, primitive: Option<Ty>, v: Expr) -> Res<Expr> {
        let t = primitive.unwrap_or_else(|| inner(&v.ty).unwrap_or(&v.ty).clone());
        if !t.primitive() {
            return Err("NonZero needs a Rust primitive integer".into());
        }
        if method == "new" {
            if v.ty != t {
                return Err("NonZero::new requires a primitive integer of matching width".into());
            }
            return Ok(self.nonzero_new(v, false));
        }
        self.nonzero_from(v, t, method == "try_from")
    }

    // An Option or iterator can use a constructor or unary method
    // directly. Accept only the receiver type of that function item.
    pub(super) fn nonzero_callback(
        &mut self,
        expr: &E,
        values: &[Expr],
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(Member { primitive, method }) = self.nonzero_member(expr, hint)? else {
            return Ok(None);
        };
        count(&method, values.len(), 1)?;
        let v = values[0].clone();
        let result = match method.as_str() {
            "new" | "from" | "try_from" => self.nonzero_construct(&method, primitive, v)?,
            _ => {
                let Some(t) = inner(&v.ty) else {
                    return Err("expected a NonZero callback receiver".into());
                };
                if primitive.as_ref().is_some_and(|p| p != t) {
                    return Err("NonZero callback has the wrong integer type".into());
                }
                self.nonzero_method(v, &method, vec![], hint)?
            }
        };
        match hint {
            Some(t) => result.expect(t).map(Some),
            None => Ok(Some(result)),
        }
    }

    fn nonzero_new(&mut self, v: Expr, fallible: bool) -> Expr {
        let target = Ty::NonZero(Box::new(v.ty.clone())).outcome(
            fallible.then_some(&Ty::ConversionError(ConversionKind::TryFromIntError)),
            self.defs,
        );
        if let [Step::Call(Call {
            op: Op::Literal(n), ..
        })] = v.code.as_slice()
        {
            if n == "0" {
                return outcomes::absent(None, &target);
            }
            return outcomes::wrap(mark(v), &target);
        }
        let mut code = vec![];
        let x = self.save(v, &mut code);
        let test = compare("!=", x.clone(), Expr::literal(x.ty.clone(), 0));
        let yes = outcomes::wrap(mark(x), &target);
        let no = outcomes::absent(None, &target);
        numbers::prefix(code, select(test, yes, no))
    }

    // Use the primitive checked narrowing kernel. It detects sign changes
    // as well as truncation, before granting the refinement to the result.
    fn nonzero_from(&mut self, v: Expr, t: Ty, fallible: bool) -> Res<Expr> {
        if v.ty == t && fallible {
            return Ok(self.nonzero_new(v, true));
        }
        let Some(source) = inner(&v.ty) else {
            return Err("use NonZero::new or try_from on the matching primitive integer".into());
        };
        if fallible {
            let kind = if wide_enough(source, &t) {
                ConversionKind::Infallible
            } else {
                ConversionKind::TryFromIntError
            };
            let narrow = Expr::optional(Optional::Narrow(t), vec![raw(v)]);
            return Ok(self.checked_nonzero(narrow, Some(kind)));
        }
        if !wide_enough(source, &t) {
            return Err("use NonZero::try_from for a narrowing or signed conversion".into());
        }
        Ok(mark(Expr::call(Op::Convert, vec![raw(v)], t)))
    }

    // The physical option carrier is unchanged. Rebuild the selected arm
    // explicitly so a failed primitive operation cannot yield a value.
    fn checked_nonzero(&mut self, input: Expr, error: Option<ConversionKind>) -> Expr {
        let mut code = vec![];
        let v = self.save(input, &mut code);
        let (inner, _) = outcomes::parts(&v.ty).unwrap();
        let success = mark(outcomes::get(&v, inner));
        let ty = success
            .ty
            .clone()
            .outcome(error.map(Ty::ConversionError).as_ref(), self.defs);
        let yes = outcomes::wrap(success, &ty);
        let no = outcomes::absent(None, &ty);
        numbers::prefix(code, select(outcomes::present(&v), yes, no))
    }

    pub(super) fn nonzero_conversion(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        if !m.args.is_empty() || m.method != "try_into" {
            return Ok(None);
        }
        if m.turbofish.is_some() {
            return Err("annotate the Result type of try_into".into());
        }
        let Some(Ty::LocalResult(ok, _)) = hint else {
            return Ok(None);
        };
        let Ty::NonZero(t) = ok.as_ref() else {
            return Ok(None);
        };
        let v = self.expr(&m.receiver, None)?;
        self.nonzero_from(v, *t.clone(), true).map(Some)
    }

    pub(super) fn nonzero_method(
        &mut self,
        v: Expr,
        id: &str,
        args: Args,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let ty = v.ty.clone();
        let t = inner(&ty).unwrap();
        let signed = t.integer().unwrap().1;
        let x = raw(v);
        match (id, args.as_slice()) {
            ("get", []) => return Ok(x),
            ("into", []) => {
                let target = hint.ok_or("annotate the target of NonZero::into")?;
                if target == t {
                    return Ok(x);
                }
                let dest = inner(target)
                    .ok_or("a NonZero converts to its primitive or a wider NonZero")?;
                return self.nonzero_from(mark(x), dest.clone(), false);
            }
            ("leading_zeros" | "trailing_zeros", []) => return self.method(x, id, args, None),
            ("is_positive" | "is_negative", []) if signed => return self.method(x, id, args, None),
            ("ilog2" | "ilog10" | "is_power_of_two", []) if !signed => {
                return self.method(x, id, args, None)
            }
            ("count_ones", []) => return self.method(x, id, args, None).map(mark),
            ("cast_signed" | "isqrt" | "checked_next_power_of_two", []) if !signed => {}
            ("checked_add" | "saturating_add", [_]) if !signed => {}
            ("checked_pow" | "saturating_pow", [_]) => {}
            (
                "abs" | "unsigned_abs" | "checked_abs" | "wrapping_abs" | "saturating_abs"
                | "overflowing_abs" | "cast_unsigned" | "checked_neg" | "overflowing_neg"
                | "saturating_neg" | "wrapping_neg",
                [],
            ) if signed => {}
            ("neg", []) if signed => return self.method(x, "strict_neg", args, None).map(mark),
            ("checked_mul" | "saturating_mul" | "midpoint" | "div_ceil", [arg])
                if !signed || id.ends_with("_mul") =>
            {
                let y = self.expr(arg, Some(&ty))?;
                return self.nonzero_pair(x, id, raw(y));
            }
            _ => return Err(format!("unsupported NonZero method {id} for {t:?}")),
        }
        let value = self.method(x, id, args, None)?;
        Ok(match value.ty {
            Ty::Option(_) => self.checked_nonzero(value, None),
            Ty::Tuple(_) => {
                // Overflowing negation and absolute value preserve MIN,
                // paired with a flag. Evaluate the operand only once.
                let mut code = vec![];
                let pair = self.save(value, &mut code);
                let n = mark(Expr::call(
                    Op::Field("0".into()),
                    vec![pair.clone()],
                    t.clone(),
                ));
                let flag = Expr::call(Op::Field("1".into()), vec![pair], Ty::Bool);
                let result = Expr::call(
                    Op::Pack(vec![]),
                    vec![n, flag],
                    Ty::Tuple(vec![ty, Ty::Bool]),
                );
                numbers::prefix(code, result)
            }
            _ => mark(value),
        })
    }

    fn nonzero_pair(&mut self, x: Expr, id: &str, y: Expr) -> Res<Expr> {
        let mut code = vec![];
        let x = self.save(x, &mut code);
        let y = self.save(y, &mut code);
        let ty = x.ty.clone();
        let value = match id {
            "div_ceil" => {
                // Both unsigned inputs are positive. This identity avoids
                // the addition overflow in (x + y - 1) / y.
                let one = Expr::literal(ty.clone(), 1);
                let before = self.arithmetic("-", x, one.clone())?;
                let lower = self.arithmetic("/", before, y)?;
                mark(self.arithmetic("+", lower, one)?)
            }
            "midpoint" => {
                // Unsigned midpoint rounds down. Working from the lower
                // endpoint keeps every intermediate in range at MAX as
                // well as preserving an integer proof of the exact result.
                let low = self.arithmetic("min", x.clone(), y.clone())?;
                let low = self.save(low, &mut code);
                let high = self.arithmetic("max", x, y)?;
                let span = self.arithmetic("-", high, low.clone())?;
                let half = self.arithmetic("/", span, Expr::literal(ty, 2))?;
                mark(self.arithmetic("+", low, half)?)
            }
            _ => {
                let product =
                    Expr::optional(Optional::Arithmetic("*".into()), vec![x.clone(), y.clone()]);
                if id == "checked_mul" {
                    self.checked_nonzero(product, None)
                } else {
                    let (min, max) = ty.bounds();
                    let max = Expr::literal(ty.clone(), max);
                    let fallback = if ty.integer().unwrap().1 {
                        let zero = Expr::literal(ty.clone(), 0);
                        let negative =
                            compare("!=", compare("<", x, zero.clone()), compare("<", y, zero));
                        select(negative, Expr::literal(ty.clone(), min), max)
                    } else {
                        max
                    };
                    mark(Expr::call(Op::Or, vec![product, fallback], ty))
                }
            }
        };
        Ok(numbers::prefix(code, value))
    }

    // A divisor may have the primitive type or its NonZero counterpart.
    // Preserve unsuffixed literal inference on both sides of the operator.
    pub(super) fn divisor_operand(&mut self, e: &E, expected: &Ty, op: &str) -> Res<Expr> {
        let t = inner(expected).unwrap_or(expected);
        if !matches!(op, "/" | "%" | "|") || !t.primitive() {
            return self.expr(e, Some(expected));
        }
        let value = match e {
            E::Paren(p) => return self.divisor_operand(&p.expr, expected, op),
            _ if bare(e) => self.expr(e, Some(&Ty::NonZero(Box::new(t.clone()))))?,
            E::Block(_) | E::If(_) | E::Match(_) if !inference::flexible(e) => {
                self.expr(e, None)?
            }
            _ => self.expression(e, Some(t))?,
        };
        if inner(&value.ty).is_some() {
            self.inference
                .constrain(&value, &Ty::NonZero(Box::new(t.clone())));
            return Ok(value);
        }
        self.inference.constrain(&value, t);
        value.expect(t)
    }

    pub(super) fn nonzero_binary(&self, op: &str, left: Expr, right: Expr) -> Res<Expr> {
        let (a, b) = (inner(&left.ty).is_some(), inner(&right.ty).is_some());
        let x = raw(left);
        let y = raw(right);
        if x.ty != y.ty {
            return Err("use matching primitive widths for NonZero operands".into());
        }
        match op {
            "|" => self.arithmetic(op, x, y).map(mark),
            "/" | "%" if !a && b && !x.ty.integer().unwrap().1 => self.arithmetic(op, x, y),
            "min" | "max" if a && b => self.arithmetic(op, x, y).map(mark),
            "==" | "!=" | "<" | "<=" | ">" | ">=" if a && b => self.arithmetic(op, x, y),
            _ => Err(format!(
                "invalid NonZero operation {op}. Extract the primitive with get()"
            )),
        }
    }
}
