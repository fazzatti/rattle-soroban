//! Wasm is little endian. Native byte order means the guest's byte order,
//! regardless of the host that compiles a contract.
use super::*;

fn unary(op: BitOp, value: Expr, output: Ty) -> Expr {
    Expr::call(Op::Bits(op), vec![value], output)
}

fn fixed_log(x: Expr, decimal: bool, checked: bool) -> Expr {
    let answer = unary(BitOp::CheckedLog { decimal }, x, Ty::U32.optional());
    if checked {
        answer
    } else {
        Expr::call(Op::Unwrap, vec![answer], Ty::U32)
    }
}

impl Scope<'_> {
    pub(in super::super) fn integer_function(
        &mut self,
        ty: &Ty,
        name: &str,
        args: &[&E],
    ) -> Res<Option<Expr>> {
        let value = match (name, args) {
            ("from_str_radix", [text, base]) => self.parse_radix(ty, text, base)?,
            ("min_value", []) => Expr::literal(ty.clone(), ty.bounds().0),
            ("max_value", []) => Expr::literal(ty.clone(), ty.bounds().1),
            ("from_be" | "from_le", [arg]) => {
                let v = self.expr(arg, Some(ty))?;
                if name == "from_be" {
                    unary(BitOp::SwapBytes, v, ty.clone())
                } else {
                    v
                }
            }
            ("from_be_bytes" | "from_le_bytes" | "from_ne_bytes", [arg]) => {
                let len = ty.integer().unwrap().0 / 8;
                let input = self
                    .array_literal("bytesn", arg, None)?
                    .expect(&Ty::BytesN(len))?;
                let v = unary(BitOp::DecodeLe, input, ty.clone());
                if name == "from_be_bytes" {
                    unary(BitOp::SwapBytes, v, ty.clone())
                } else {
                    v
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(value))
    }

    pub(super) fn bit_method(
        &mut self,
        recv: &Expr,
        id: &str,
        args: &[&E],
        width: u32,
        signed: bool,
    ) -> Res<Option<Expr>> {
        let mut code = vec![];
        let ty = recv.ty.clone();
        let swap = || unary(BitOp::SwapBytes, recv.clone(), ty.clone());
        let value = match (id, args) {
            ("isqrt", []) | ("checked_isqrt", []) if signed || id == "isqrt" => {
                let x = self.save(recv.clone(), &mut code);
                let positive = self.arithmetic(">=", x.clone(), Expr::literal(ty.clone(), 0))?;
                let root = unary(BitOp::Root, x, ty);
                if id == "checked_isqrt" {
                    optional(positive, root)
                } else {
                    if signed {
                        code.extend(Expr::call(Op::Assert, vec![positive], Ty::Void).code);
                        code.push(Step::Drop);
                    }
                    root
                }
            }
            ("ilog2" | "checked_ilog2" | "ilog10" | "checked_ilog10", []) => {
                fixed_log(recv.clone(), id.ends_with("10"), id.starts_with("checked_"))
            }
            ("ilog" | "checked_ilog", [arg]) => {
                let x = self.save(recv.clone(), &mut code);
                let base = self.expr(arg, Some(&ty))?.expect(&ty)?;
                // Only discard a literal, never an expression that happens
                // to end in one. Rust evaluates both operands before testing.
                if let [Step::Call(Call {
                    op: Op::Literal(n), ..
                })] = base.code.as_slice()
                {
                    if n == "2" || n == "10" {
                        let answer = fixed_log(x, n == "10", id == "checked_ilog");
                        return Ok(Some(prefix(code, answer)));
                    }
                }
                let base = self.save(base, &mut code);
                let positive = self.arithmetic(">", x.clone(), Expr::literal(ty.clone(), 0))?;
                let ok = self.arithmetic(">=", base.clone(), Expr::literal(ty, 2))?;
                let valid = self.arithmetic("&&", positive, ok)?;
                let answer = Expr::call(Op::Bits(BitOp::Log), vec![x, base], Ty::U32);
                if id.starts_with("checked_") {
                    optional(valid, answer)
                } else {
                    code.extend(Expr::call(Op::Assert, vec![valid], Ty::Void).code);
                    code.push(Step::Drop);
                    answer
                }
            }
            (
                "count_ones" | "count_zeros" | "leading_ones" | "leading_zeros" | "trailing_ones"
                | "trailing_zeros",
                [],
            ) => {
                let mut x = recv.clone();
                if matches!(id, "count_zeros" | "leading_ones" | "trailing_ones") {
                    let mask = if signed {
                        "-1".to_string()
                    } else {
                        ty.bounds().1
                    };
                    x = self.arithmetic("^", x, Expr::literal(ty, mask))?;
                }
                let op = if id.starts_with("count") {
                    BitOp::Population
                } else if id.starts_with("leading") {
                    BitOp::Leading
                } else {
                    BitOp::Trailing
                };
                unary(op, x, Ty::U32)
            }
            ("to_be" | "swap_bytes", []) => swap(),
            ("to_le", []) => recv.clone(),
            ("reverse_bits", []) => unary(BitOp::ReverseBits, recv.clone(), ty),
            ("to_be_bytes" | "to_le_bytes" | "to_ne_bytes", []) => {
                let v = if id == "to_be_bytes" {
                    swap()
                } else {
                    recv.clone()
                };
                unary(BitOp::EncodeLe, v, Ty::BytesN(width / 8))
                    .array_view(Ty::Array(Box::new(Ty::U8), width / 8))
            }
            ("rotate_left" | "rotate_right", [arg]) => {
                let n = self.expr(arg, Some(&Ty::U32))?;
                Expr::call(
                    Op::Bits(BitOp::Rotate {
                        left: id == "rotate_left",
                    }),
                    vec![recv.clone(), n],
                    ty,
                )
            }
            ("is_power_of_two", []) if !signed => {
                let ones = unary(BitOp::Population, recv.clone(), Ty::U32);
                self.arithmetic("==", ones, Expr::literal(Ty::U32, 1))?
            }
            ("checked_next_power_of_two" | "next_power_of_two", []) if !signed => {
                let x = self.save(recv.clone(), &mut code);
                let one = Expr::literal(ty.clone(), 1);
                let before =
                    self.arithmetic("-", self.arithmetic("max", x, one.clone())?, one.clone())?;
                let count = unary(BitOp::Leading, before, Ty::U32);
                let shift = self.arithmetic("-", Expr::literal(Ty::U32, width), count)?;
                if id.starts_with("checked_") {
                    Expr::optional(Optional::Arithmetic("<<".into()), vec![one, shift])
                } else {
                    self.arithmetic("<<", one, shift)?
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(prefix(code, value)))
    }
}
