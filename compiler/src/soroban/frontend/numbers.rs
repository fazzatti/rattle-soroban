//! Rust primitive methods which need more than one checked operation.
//! Save operands before using them in both the calculation and its fallback.
use super::*;

impl Scope<'_> {
    pub(super) fn primitive_method(
        &mut self,
        recv: &Expr,
        id: &str,
        args: &[&E],
    ) -> Res<Option<Expr>> {
        let ty = recv.ty.clone();
        let (width, signed) = ty.integer().unwrap();
        let [other] = args else { return Ok(None) };
        let (mode, name) = id.split_once('_').unwrap_or(("", id));
        let op = match (mode, name) {
            ("wrapping" | "saturating" | "overflowing", "add") => "+",
            ("wrapping" | "saturating" | "overflowing", "sub") => "-",
            ("wrapping" | "saturating" | "overflowing", "mul") => "*",
            ("wrapping" | "overflowing", "shl") => "<<",
            ("wrapping" | "overflowing", "shr") => ">>",
            ("" | "checked" | "wrapping" | "saturating" | "overflowing", "pow") => "pow",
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
            Ok(Expr::call(
                Op::Arithmetic(format!("wrapping_{name}")),
                vec![left.clone(), right.clone()],
                ty.clone(),
            ))
        };
        let value = match mode {
            "" => Expr::call(Op::Arithmetic(op.into()), vec![left, right], ty),
            "checked" => checked(),
            "wrapping" => wrapping()?,
            "overflowing" => {
                let ok = Expr::call(Op::IsSome, vec![checked()], Ty::Bool);
                let flag = self.arithmetic("==", ok, Expr::literal(Ty::Bool, 0))?;
                Expr::call(
                    Op::Pack(vec![]),
                    vec![wrapping()?, flag],
                    Ty::Tuple(vec![ty, Ty::Bool]),
                )
            }
            _ => {
                let zero = Expr::literal(ty.clone(), 0);
                let (min, max) = ty.bounds();
                let max = Expr::literal(ty.clone(), max);
                let fallback = if signed {
                    let neg = self.arithmetic("<", left.clone(), zero.clone())?;
                    let below = match op {
                        "+" => self.arithmetic("<", right.clone(), zero)?,
                        "-" => self.arithmetic(">", right.clone(), zero)?,
                        "*" => {
                            self.arithmetic("!=", neg, self.arithmetic("<", right.clone(), zero)?)?
                        }
                        _ => {
                            let odd =
                                self.arithmetic("&", right.clone(), Expr::literal(Ty::U32, 1))?;
                            let odd = self.arithmetic("==", odd, Expr::literal(Ty::U32, 1))?;
                            self.arithmetic("&&", neg, odd)?
                        }
                    };
                    expr::branch(below, Expr::literal(ty.clone(), min), max)?
                } else if op == "-" {
                    zero
                } else {
                    max
                };
                Expr::call(Op::Or, vec![checked(), fallback], ty)
            }
        };
        code.extend(value.code);
        Ok(Some(Expr { ty: value.ty, code }))
    }
}
