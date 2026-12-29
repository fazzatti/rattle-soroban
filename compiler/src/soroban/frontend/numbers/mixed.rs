//! Mixed signedness and carry propagation. Compute the low word once,
//! then detect an endpoint crossing in the result type's ordering.
use super::*;

impl Scope<'_> {
    pub(super) fn mixed_integer(
        &mut self,
        recv: &Expr,
        id: &str,
        args: &[&E],
        signed: bool,
    ) -> Res<Option<Expr>> {
        let ty = &recv.ty;
        let other = opposite(ty);
        let mut code = vec![];
        let save = |scope: &mut Self, arg: &E, t: &Ty, code: &mut Code| -> Res<Expr> {
            let v = scope.expr(arg, Some(t))?;
            Ok(scope.save(v, code))
        };
        let value = match (id, args) {
            ("checked_signed_diff", [rhs]) if !signed => {
                let x = self.save(recv.clone(), &mut code);
                let y = save(self, rhs, ty, &mut code)?;
                let less = self.arithmetic("<", x.clone(), y.clone())?;
                let diff = self.save(cast(wrapped("sub", x, y), other.clone()), &mut code);
                let negative = self.arithmetic("<", diff.clone(), Expr::literal(other, 0))?;
                optional(self.arithmetic("==", less, negative)?, diff)
            }
            ("carrying_add" | "borrowing_sub", [rhs, carry]) if !signed => {
                let x = self.save(recv.clone(), &mut code);
                let y = save(self, rhs, ty, &mut code)?;
                let c = save(self, carry, &Ty::Bool, &mut code)?;
                let plus = id == "carrying_add";
                let op = if plus { "add" } else { "sub" };
                let low = wrapped(op, x.clone(), y);
                let bit = select(
                    c.clone(),
                    Expr::literal(ty.clone(), 1),
                    Expr::literal(ty.clone(), 0),
                );
                let result = self.save(wrapped(op, low, bit), &mut code);
                let crossed =
                    self.arithmetic(if plus { "<" } else { ">" }, result.clone(), x.clone())?;
                // MAX plus a carry advances by one complete modulus.
                let same = self.arithmetic("==", result.clone(), x)?;
                let overflow = self.arithmetic("||", crossed, self.arithmetic("&&", same, c)?)?;
                pair(result, overflow)
            }
            ("carrying_mul", [_, _]) | ("carrying_mul_add", [_, _, _]) if !signed => {
                // Both methods share one four-word operation. Freeze the
                // arguments left to right, even if tuple scalarization will
                // later need two projections of the same operands.
                let mut inputs = vec![self.save(recv.clone(), &mut code)];
                for arg in args {
                    inputs.push(save(self, arg, ty, &mut code)?);
                }
                if inputs.len() == 3 {
                    inputs.push(self.save(Expr::literal(ty.clone(), 0), &mut code));
                }
                Expr::call(
                    Op::CarryProduct(CarryPart::Pair),
                    inputs,
                    Ty::Tuple(vec![ty.clone(), ty.clone()]),
                )
            }
            (_, [rhs]) => {
                let Some((mode, name)) = id.split_once('_') else {
                    return Ok(None);
                };
                let Some(op @ ("add" | "sub")) =
                    name.strip_suffix(if signed { "_unsigned" } else { "_signed" })
                else {
                    return Ok(None);
                };
                if !matches!(
                    mode,
                    "checked" | "strict" | "saturating" | "wrapping" | "overflowing"
                ) {
                    return Ok(None);
                }
                let x = self.save(recv.clone(), &mut code);
                let y = save(self, rhs, &other, &mut code)?;
                let add = op == "add";
                let result = wrapped(op, x.clone(), cast(y.clone(), ty.clone()));
                if mode == "wrapping" {
                    return Ok(Some(prefix(code, result)));
                }
                let result = self.save(result, &mut code);
                let decreasing = if signed {
                    Expr::literal(Ty::Bool, u8::from(!add))
                } else {
                    self.arithmetic(if add { "<" } else { ">=" }, y, Expr::literal(other, 0))?
                };
                let above = self.arithmetic("<", result.clone(), x.clone())?;
                let below = self.arithmetic(">", result.clone(), x)?;
                let overflow = select(decreasing.clone(), below, above);
                match mode {
                    "overflowing" => pair(result, overflow),
                    "saturating" => {
                        let (lo, hi) = ty.bounds();
                        let bound = select(
                            decreasing,
                            Expr::literal(ty.clone(), lo),
                            Expr::literal(ty.clone(), hi),
                        );
                        select(overflow, bound, result)
                    }
                    _ => {
                        let valid = self.arithmetic("==", overflow, Expr::literal(Ty::Bool, 0))?;
                        if mode == "checked" {
                            optional(valid, result)
                        } else {
                            code.extend(Expr::call(Op::Assert, vec![valid], Ty::Void).code);
                            code.push(Step::Drop);
                            result
                        }
                    }
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(prefix(code, value)))
    }
}
