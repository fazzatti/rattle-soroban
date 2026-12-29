//! Division families share Rust's two failure cases. Zero always traps
//! outside checked arithmetic. Only MIN / -1 is an overflow.
use super::*;

impl Scope<'_> {
    pub(super) fn division(
        &mut self,
        recv: &Expr,
        id: &str,
        args: &[&E],
        signed: bool,
    ) -> Res<Option<Expr>> {
        let [arg] = args else { return Ok(None) };
        let (mode, name) = match id {
            "div_euclid" | "div_ceil" | "is_multiple_of" | "next_multiple_of" => ("", id),
            _ => id.split_once('_').unwrap_or(("", id)),
        };
        let op = match (mode, name) {
            ("strict" | "saturating" | "overflowing" | "wrapping", "div")
            | ("" | "strict" | "checked" | "wrapping" | "overflowing", "div_euclid") => "/",
            ("strict" | "wrapping" | "overflowing", "rem") => "%",
            ("strict" | "wrapping" | "overflowing", "rem_euclid") => "rem_euclid",
            ("", "is_multiple_of" | "div_ceil" | "next_multiple_of")
            | ("checked", "next_multiple_of")
                if !signed =>
            {
                "%"
            }
            _ => return Ok(None),
        };
        let y = self.expr(arg, Some(&recv.ty))?;
        self.primitive_div(recv, y, mode, name, op).map(Some)
    }

    pub(in super::super) fn primitive_div(
        &mut self,
        recv: &Expr,
        y: Expr,
        mode: &str,
        name: &str,
        op: &str,
    ) -> Res<Expr> {
        let mut code = vec![];
        let ty = &recv.ty;
        let signed = ty.integer().unwrap().1;
        let x = self.save(recv.clone(), &mut code);
        let y = self.save(y, &mut code);
        let number = |n| Expr::literal(ty.clone(), n);
        let zero = self.arithmetic("==", y.clone(), number(0))?;
        let rem = || self.arithmetic("%", x.clone(), y.clone());
        let value = match name {
            "is_multiple_of" => {
                let r = select(zero.clone(), x.clone(), rem()?);
                self.arithmetic("==", r, number(0))?
            }
            "div_ceil" => {
                let q = self.arithmetic("/", x.clone(), y.clone())?;
                let extra = select(
                    self.arithmetic("==", rem()?, number(0))?,
                    number(0),
                    number(1),
                );
                self.arithmetic("+", q, extra)?
            }
            "next_multiple_of" => {
                let r = self.save(
                    if mode == "checked" {
                        select(zero.clone(), number(0), rem()?)
                    } else {
                        rem()?
                    },
                    &mut code,
                );
                let extra = select(
                    self.arithmetic("==", r.clone(), number(0))?,
                    number(0),
                    self.arithmetic("-", y.clone(), r)?,
                );
                if mode == "checked" {
                    let value = Expr::optional(Optional::Arithmetic("+".into()), vec![x, extra]);
                    select(zero.clone(), Expr::literal(value.ty.clone(), 0), value)
                } else {
                    self.arithmetic("+", x, extra)?
                }
            }
            _ => {
                let (min, max) = ty.bounds();
                let overflow = if signed {
                    let first =
                        self.arithmetic("==", x.clone(), Expr::literal(ty.clone(), &min))?;
                    let second = self.arithmetic("==", y.clone(), number(-1))?;
                    self.arithmetic("&&", first, second)?
                } else {
                    Expr::literal(Ty::Bool, 0)
                };
                let normal = self.arithmetic(op, x.clone(), y.clone())?;
                let normal = if signed && name == "div_euclid" {
                    // The truncating quotient needs one unit of adjustment
                    // exactly when the truncating remainder is negative.
                    let adjust = self.arithmetic("<", rem()?, number(0))?;
                    let delta = select(
                        self.arithmetic("<", y.clone(), number(0))?,
                        number(1),
                        number(-1),
                    );
                    self.arithmetic("+", normal, select(adjust, delta, number(0)))?
                } else {
                    normal
                };
                match mode {
                    "checked" => {
                        let failure = self.arithmetic("||", zero.clone(), overflow)?;
                        optional(
                            self.arithmetic("==", failure, Expr::literal(Ty::Bool, 0))?,
                            normal,
                        )
                    }
                    "saturating" => select(overflow, Expr::literal(ty.clone(), max), normal),
                    "wrapping" | "overflowing" => {
                        let fallback = if op == "/" {
                            Expr::literal(ty.clone(), min)
                        } else {
                            number(0)
                        };
                        let value = select(overflow.clone(), fallback, normal);
                        if mode == "overflowing" {
                            pair(value, overflow)
                        } else {
                            value
                        }
                    }
                    _ => normal,
                }
            }
        };
        Ok(prefix(code, value))
    }
}
