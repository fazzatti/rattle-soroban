//! Rust primitive methods which need more than one checked operation.
//! Save operands before using them in both the calculation and its fallback.
use super::*;
use expr::select;
pub(super) mod ascii;
mod bits;
mod division;
mod mixed;

fn pair(value: Expr, flag: Expr) -> Expr {
    let ty = Ty::Tuple(vec![value.ty.clone(), flag.ty.clone()]);
    Expr::call(Op::Pack(vec![]), vec![value, flag], ty)
}

pub(super) fn optional(test: Expr, value: Expr) -> Expr {
    let ty = Ty::Option(Box::new(value.ty.clone()));
    select(
        test,
        Expr::call(Op::Wrap, vec![value], ty.clone()),
        Expr::literal(ty, 0),
    )
}

fn wrapped(op: &str, x: Expr, y: Expr) -> Expr {
    let ty = x.ty.clone();
    Expr::call(Op::Arithmetic(format!("wrapping_{op}")), vec![x, y], ty)
}

fn unsigned(ty: &Ty) -> Ty {
    match ty {
        Ty::U8 | Ty::I8 => Ty::U8,
        Ty::U16 | Ty::I16 => Ty::U16,
        Ty::U32 | Ty::I32 => Ty::U32,
        Ty::U64 | Ty::I64 => Ty::U64,
        _ => Ty::U128,
    }
}

fn opposite(ty: &Ty) -> Ty {
    match ty {
        Ty::U8 => Ty::I8,
        Ty::U16 => Ty::I16,
        Ty::U32 => Ty::I32,
        Ty::U64 => Ty::I64,
        Ty::U128 => Ty::I128,
        _ => unsigned(ty),
    }
}

fn cast(x: Expr, ty: Ty) -> Expr {
    Expr::call(Op::IntCast, vec![x], ty)
}

pub(super) fn prefix(mut code: Code, value: Expr) -> Expr {
    code.extend(value.code);
    Expr { ty: value.ty, code }
}

impl Scope<'_> {
    pub(super) fn primitive_method(
        &mut self,
        recv: &Expr,
        id: &str,
        args: &[&E],
    ) -> Res<Option<Expr>> {
        let ty = recv.ty.clone();
        // num_integer::Roots uses the same floor and negative-input trap.
        let id = if id == "sqrt" { "isqrt" } else { id };
        let (width, signed) = ty.integer().unwrap();
        if ty == Ty::U8 && id.contains("ascii") {
            return self.ascii_method(recv, id, args);
        }
        if let Some(value) = self.bit_method(recv, id, args, width, signed)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.mixed_integer(recv, id, args, signed)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.integer_derived(recv, id, args, signed)? {
            return Ok(Some(value));
        }
        let [other] = args else { return Ok(None) };
        let (mode, name) = id.split_once('_').unwrap_or(("", id));
        let op = match (mode, name) {
            ("strict" | "wrapping" | "saturating" | "overflowing", "add") => "+",
            ("strict" | "wrapping" | "saturating" | "overflowing", "sub") => "-",
            ("strict" | "wrapping" | "saturating" | "overflowing", "mul") => "*",
            ("strict" | "wrapping" | "overflowing", "shl") => "<<",
            ("strict" | "wrapping" | "overflowing", "shr") => ">>",
            ("" | "strict" | "checked" | "wrapping" | "saturating" | "overflowing", "pow") => "pow",
            _ => return Ok(None),
        };
        let shift = matches!(op, "<<" | ">>");
        let rhs = self.expr(
            other,
            Some(if shift || name == "pow" {
                &Ty::U32
            } else {
                &ty
            }),
        )?;
        self.primitive_op(recv, rhs, mode, name, op).map(Some)
    }

    // The arithmetic tuple structs and primitive methods share one
    // overflow kernel, including the masked count used by Wasm shifts.
    pub(super) fn primitive_op(
        &mut self,
        recv: &Expr,
        rhs: Expr,
        mode: &str,
        name: &str,
        op: &str,
    ) -> Res<Expr> {
        let ty = recv.ty.clone();
        let (width, signed) = ty.integer().unwrap();
        let shift = matches!(op, "<<" | ">>");
        // Keep both operands in evaluation order. The primitive adapter
        // can clamp directly on words, before packing its result.
        if mode == "saturating" && matches!(op, "+" | "-" | "*") {
            return Ok(Expr::call(
                Op::Arithmetic(format!("saturating_{name}")),
                vec![recv.clone(), rhs],
                ty,
            ));
        }
        let mut code = vec![];
        let (left, right) = if matches!(mode, "saturating" | "overflowing") {
            (
                self.save(recv.clone(), &mut code),
                self.save(rhs, &mut code),
            )
        } else {
            (recv.clone(), rhs)
        };
        let checked = || {
            Expr::optional(
                Optional::Arithmetic(op.into()),
                vec![left.clone(), right.clone()],
            )
        };
        let wrapping = || -> Res<Expr> {
            if shift {
                let by = self.arithmetic("&", right.clone(), Expr::literal(Ty::U32, width - 1))?;
                return self.arithmetic(op, left.clone(), by);
            }
            Ok(wrapped(name, left.clone(), right.clone()))
        };
        let value = match mode {
            "" | "strict" => Expr::call(Op::Arithmetic(op.into()), vec![left, right], ty),
            "checked" => checked(),
            "wrapping" => wrapping()?,
            "overflowing" => {
                let ok = Expr::call(Op::IsSome, vec![checked()], Ty::Bool);
                let flag = self.arithmetic("==", ok, Expr::literal(Ty::Bool, 0))?;
                pair(wrapping()?, flag)
            }
            _ => {
                let zero = Expr::literal(ty.clone(), 0);
                let (min, max) = ty.bounds();
                let max = Expr::literal(ty.clone(), max);
                let fallback = if signed {
                    let neg = self.arithmetic("<", left.clone(), zero)?;
                    let odd = self.arithmetic("&", right.clone(), Expr::literal(Ty::U32, 1))?;
                    let odd = self.arithmetic("==", odd, Expr::literal(Ty::U32, 1))?;
                    let below = self.arithmetic("&&", neg, odd)?;
                    select(below, Expr::literal(ty.clone(), min), max)
                } else {
                    max
                };
                // Only compiler-generated saturation bounds are lazy. A
                // user-specified unwrap_or still evaluates both arguments.
                let result = self.save(checked(), &mut code);
                let present = Expr::call(Op::IsSome, vec![result.clone()], Ty::Bool);
                select(present, Expr::call(Op::Unwrap, vec![result], ty), fallback)
            }
        };
        Ok(prefix(code, value))
    }
}

impl Scope<'_> {
    fn integer_derived(
        &mut self,
        recv: &Expr,
        id: &str,
        args: &[&E],
        signed: bool,
    ) -> Res<Option<Expr>> {
        let ty = &recv.ty;
        let zero = || Expr::literal(ty.clone(), 0);
        let one = || Expr::literal(ty.clone(), 1);
        let mut code = vec![];
        let mut operands = |scope: &mut Self, arg: &E, t: &Ty| -> Res<(Expr, Expr)> {
            let x = scope.save(recv.clone(), &mut code);
            let y = scope.expr(arg, Some(t))?;
            Ok((x, scope.save(y, &mut code)))
        };
        let value = match (id, args) {
            ("cast_signed", []) if !signed => cast(recv.clone(), opposite(ty)),
            ("cast_unsigned", []) if signed => cast(recv.clone(), opposite(ty)),
            ("is_positive", []) if signed => self.arithmetic(">", recv.clone(), zero())?,
            ("is_negative", []) if signed => self.arithmetic("<", recv.clone(), zero())?,
            ("signum", []) if signed => {
                let x = self.save(recv.clone(), &mut code);
                select(
                    self.arithmetic("<", x.clone(), zero())?,
                    Expr::literal(ty.clone(), -1),
                    select(self.arithmetic(">", x, zero())?, one(), zero()),
                )
            }
            ("checked_neg" | "strict_neg" | "wrapping_neg" | "overflowing_neg", [])
            | (
                "saturating_neg" | "abs" | "strict_abs" | "checked_abs" | "saturating_abs"
                | "wrapping_abs" | "overflowing_abs" | "unsigned_abs",
                [],
            ) if signed || (id.ends_with("_neg") && id != "saturating_neg") => {
                let x = self.save(recv.clone(), &mut code);
                let limit =
                    self.arithmetic("==", x.clone(), Expr::literal(ty.clone(), ty.bounds().0))?;
                let overflow = if signed {
                    limit
                } else {
                    self.arithmetic("!=", x.clone(), zero())?
                };
                let magnitude = if id.ends_with("abs") {
                    select(
                        self.arithmetic("<", x.clone(), zero())?,
                        wrapped("sub", zero(), x.clone()),
                        x,
                    )
                } else {
                    wrapped("sub", zero(), x)
                };
                match id.split_once('_').map(|(mode, _)| mode) {
                    Some("wrapping") => magnitude,
                    Some("unsigned") => cast(magnitude, unsigned(ty)),
                    Some("checked") => optional(
                        self.arithmetic("==", overflow, Expr::literal(Ty::Bool, 0))?,
                        magnitude,
                    ),
                    Some("overflowing") => pair(magnitude, overflow),
                    Some("saturating") => select(
                        overflow,
                        Expr::literal(ty.clone(), ty.bounds().1),
                        magnitude,
                    ),
                    _ => {
                        let safe = self.arithmetic("==", overflow, Expr::literal(Ty::Bool, 0))?;
                        code.extend(Expr::call(Op::Assert, vec![safe], Ty::Void).code);
                        code.push(Step::Drop);
                        magnitude
                    }
                }
            }
            ("abs_diff" | "midpoint", [arg]) => {
                let rhs = self.expr(arg, Some(ty))?;
                let result = if id == "abs_diff" {
                    unsigned(ty)
                } else {
                    ty.clone()
                };
                Expr::call(Op::Arithmetic(id.into()), vec![recv.clone(), rhs], result)
            }
            ("clamp", [min, max]) => {
                let (x, low) = operands(self, min, ty)?;
                let high = self.expr(max, Some(ty))?;
                let high = self.save(high, &mut code);
                let ordered = self.arithmetic("<=", low.clone(), high.clone())?;
                code.extend(Expr::call(Op::Assert, vec![ordered], Ty::Void).code);
                code.push(Step::Drop);
                self.arithmetic("min", self.arithmetic("max", low, x)?, high)?
            }
            ("unbounded_shl" | "unbounded_shr", [by]) => {
                let (x, n) = operands(self, by, &Ty::U32)?;
                let width = ty.integer().unwrap().0;
                let valid = self.arithmetic("<", n.clone(), Expr::literal(Ty::U32, width))?;
                let right = id == "unbounded_shr";
                let shift = self.arithmetic(if right { ">>" } else { "<<" }, x.clone(), n)?;
                let rest = if signed && right {
                    self.arithmetic(">>", x, Expr::literal(Ty::U32, width - 1))?
                } else {
                    zero()
                };
                select(valid, shift, rest)
            }
            _ => return self.division(recv, id, args, signed),
        };
        Ok(Some(prefix(code, value)))
    }
}
