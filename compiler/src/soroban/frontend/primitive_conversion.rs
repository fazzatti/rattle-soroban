//! Rust primitive conversion traits. In particular, a successful cast
//! on a 32-bit machine does not imply the existence of a From impl.
//! The nominal pointer type is needed during resolution, not at the ABI.
use super::*;
use expr::select;
use slices::compare;
use types::ConversionKind;

mod paths;

#[derive(Clone, PartialEq)]
struct Scalar {
    ty: Ty,
    pointer: bool,
}

impl Scalar {
    fn new(ty: &Ty, pointer: bool) -> Option<Self> {
        if ty.primitive() || matches!(ty, Ty::Char | Ty::Bool) {
            Some(Self {
                ty: ty.clone(),
                pointer: pointer && matches!(ty, Ty::U32 | Ty::I32),
            })
        } else {
            None
        }
    }

    fn name(&self) -> String {
        if self.pointer {
            return if self.ty == Ty::U32 {
                "usize".into()
            } else {
                "isize".into()
            };
        }
        format!("{:?}", self.ty).to_ascii_lowercase()
    }

    // Rust 1.96 core/src/convert/num.rs and core/src/char/convert.rs.
    // From is portable across pointer widths. For non-identity impls a
    // source pointer may be wider than any fixed destination, while a
    // destination pointer is guaranteed only 16 bits.
    fn kind(&self, target: &Self) -> Option<ConversionKind> {
        use ConversionKind::*;
        if self == target {
            return Some(Infallible);
        }
        Some(match (&self.ty, &target.ty) {
            (Ty::Bool, t) if t.primitive() => Infallible,
            (t, Ty::Bool) if t.primitive() && !self.pointer => TryFromIntError,
            (Ty::Char, Ty::U8 | Ty::U16) => TryFromCharError,
            (Ty::Char, Ty::U32) if target.pointer => TryFromCharError,
            (Ty::Char, Ty::U32 | Ty::U64 | Ty::U128) => Infallible,
            (Ty::U8, Ty::Char) => Infallible,
            (Ty::U32, Ty::Char) if !self.pointer => CharTryFromError,
            (a, b) if a.primitive() && b.primitive() => {
                let (src, signed) = a.integer().unwrap();
                let (mut dst, out_signed) = b.integer().unwrap();
                if target.pointer {
                    dst = 16;
                }
                if !self.pointer && (signed == out_signed && src <= dst || !signed && src < dst) {
                    Infallible
                } else {
                    TryFromIntError
                }
            }
            _ => return None,
        })
    }
}

struct Request {
    source: Option<Scalar>,
    target: Scalar,
    fallible: bool,
    method: String,
}

impl Request {
    fn result(&self, kind: ConversionKind) -> Ty {
        Ty::LocalResult(
            Box::new(self.target.ty.clone()),
            Box::new(Ty::ConversionError(kind)),
        )
    }

    fn apply(self, scope: &mut Scope<'_>, v: Expr, pointer: bool) -> Res<Expr> {
        let dst = &self.target.ty;
        if self.method == "into" && matches!(v.ty, Ty::NonZero(_)) {
            return scope.nonzero_method(v, "into", vec![], Some(dst));
        }
        let v = match &v.ty {
            Ty::NonZero(t) if t.as_ref() == dst => v.array_view(dst.clone()),
            _ => v,
        };
        let Some(src) = Scalar::new(&v.ty, pointer) else {
            return Err(format!(
                "unknown function {}::{} for {:?}",
                self.target.name(),
                self.method,
                v.ty
            ));
        };
        if self.source.as_ref().is_some_and(|s| *s != src) {
            return Err("the conversion argument has the wrong source type".into());
        }
        let missing = || {
            format!(
                "no {} conversion from {} to {}",
                self.method,
                src.name(),
                self.target.name()
            )
        };
        let kind = src.kind(&self.target).ok_or_else(missing)?;
        if kind == ConversionKind::Infallible {
            let value = match (&src.ty, dst) {
                (a, b) if a == b => v,
                (Ty::Bool, _) => expr::boolean_integer(v, dst.clone())?,
                (_, Ty::Char) => v.array_view(Ty::Char),
                _ => {
                    let raw = if src.ty == Ty::Char {
                        v.array_view(Ty::U32)
                    } else {
                        v
                    };
                    Expr::call(Op::Convert, vec![raw], dst.clone())
                }
            };
            return Ok(if self.fallible {
                outcomes::wrap(value, &self.result(kind))
            } else {
                value
            });
        }
        if !self.fallible {
            return Err(format!("{}. Use try_from or try_into", missing()));
        }

        let result = self.result(kind);
        let fail = outcomes::absent(
            Some(Expr::void().array_view(Ty::ConversionError(kind))),
            &result,
        );
        let mut code = vec![];
        let output = match dst {
            Ty::Char => {
                let point = scope.save(v, &mut code);
                select(
                    chars::valid(&point),
                    outcomes::wrap(point.array_view(Ty::Char), &result),
                    fail,
                )
            }
            Ty::Bool => {
                // Test exact integers 0 and 1, never truncate to a low bit.
                let n = scope.save(v, &mut code);
                let zero = compare("==", n.clone(), Expr::literal(n.ty.clone(), 0));
                let one = compare("==", n.clone(), Expr::literal(n.ty, 1));
                let ok = |bit| outcomes::wrap(Expr::literal(Ty::Bool, bit), &result);
                select(zero, ok(0), select(one, ok(1), fail))
            }
            _ => {
                let raw = if src.ty == Ty::Char {
                    v.array_view(Ty::U32)
                } else {
                    v
                };
                // This is the same checked signed/unsigned kernel as
                // NonZero and the SDK. Unlike an 'as' cast it never wraps.
                if raw.ty == *dst {
                    outcomes::wrap(raw, &result)
                } else {
                    let checked = Expr::optional(Optional::Narrow(dst.clone()), vec![raw]);
                    let n = scope.save(checked, &mut code);
                    let value = outcomes::get(&n, dst);
                    select(outcomes::present(&n), outcomes::wrap(value, &result), fail)
                }
            }
        };
        Ok(numbers::prefix(code, output))
    }
}

impl Scope<'_> {
    pub(super) fn primitive_conversion(
        &mut self,
        expr: &E,
        hint: Option<&Ty>,
        pointer: bool,
    ) -> Res<Option<Expr>> {
        let mut core = borrows::strip(expr);
        let mut target = hint;
        // Rust can infer TryInto's destination from the extracted Ok
        // payload, e.g. "let n: u8 = raw.try_into().unwrap()".
        let mut outer = None;
        let result;
        if let (E::MethodCall(m), Some(t)) = (core, hint) {
            let id = m.method.to_string();
            let ok = match id.as_str() {
                "ok" => outcomes::parts(t).map(|(t, _)| t),
                "unwrap" | "unwrap_or" | "unwrap_or_default" | "expect" => Some(t),
                _ => None,
            };
            if let Some(ok) = ok.filter(|t| Scalar::new(t, false).is_some()) {
                core = borrows::strip(&m.receiver);
                result = Ty::LocalResult(Box::new(ok.clone()), Box::new(Ty::OpaqueError));
                target = Some(&result);
                outer = Some((id, m));
            }
        }
        let (request, arg) = match core {
            E::Call(c) => {
                let Some(request) = self.conversion_request(&c.func, target, pointer)? else {
                    return Ok(None);
                };
                count(&request.method, c.args.len(), 1)?;
                (request, &c.args[0])
            }
            E::MethodCall(m) if m.method == "into" || m.method == "try_into" => {
                let fallible = m.method == "try_into";
                let Some(target) = paths::destination(target, fallible, pointer) else {
                    return Ok(None);
                };
                let method = m.method.to_string();
                if m.turbofish.is_some() {
                    return Err("give into a target annotation or use Into::<T>::into".into());
                }
                count(&method, m.args.len(), 0)?;
                (
                    Request {
                        source: None,
                        target,
                        fallible,
                        method,
                    },
                    &*m.receiver,
                )
            }
            _ => return Ok(None),
        };
        // Preserve the primitive's width. In particular do not let the
        // SDK's ordinary u8 to U32Val coercion choose the Rust impl.
        let mut ptr = self.pointer_source(arg);
        let mut input = request.source.as_ref().map(|s| &s.ty);
        if expr::bare(arg) {
            if let Some(src) = &request.source {
                ptr = src.pointer;
            } else {
                // A unique integer From source fixes an unsuffixed
                // literal. Otherwise Rust falls back to i32. In
                // particular char::try_from has both u8 and u32 impls.
                input = Some(match (&request.target.ty, request.fallible) {
                    (Ty::Char | Ty::U8, false) => &Ty::U8,
                    (Ty::I8, false) => &Ty::I8,
                    _ => &Ty::I32,
                });
            }
        }
        let v = self.expression(arg, input)?;
        if let Some(t) = input {
            self.inference.constrain(&v, t);
        }
        // A temporary's inherent method can only be selected once its
        // receiver is typed. Honor it before the primitive blanket impl.
        let converted = if let (E::MethodCall(m), Some(info)) =
            (core, self.value_method(&request.method, &v))
        {
            self.temporary_receiver(m, info, v, target)?
        } else {
            request.apply(self, v, ptr)?
        };
        match outer {
            Some((id, m)) => self
                .method(converted, &id, m.args.iter().collect(), hint)
                .map(Some),
            None => Ok(Some(converted)),
        }
    }

    pub(super) fn primitive_conversion_callback(
        &mut self,
        expr: &E,
        values: &[Expr],
        references: &[usize],
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(request) = self.conversion_request(expr, hint, false)? else {
            return Ok(None);
        };
        count(&request.method, values.len(), 1)?;
        if references.first().copied().unwrap_or(0) != 0 {
            return Err("a primitive conversion callback takes an owned argument".into());
        }
        let value = request.apply(self, values[0].clone(), false)?;
        match hint {
            Some(t) => value.expect(t).map(Some),
            None => Ok(Some(value)),
        }
    }
}
