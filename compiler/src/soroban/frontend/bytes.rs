//! Preserve byte-array length at the SDK boundary. A fixed array held in
//! a local uses BytesN internally, so copying doesn't expose linear memory.
use super::*;
use calls::host_expr;

impl Scope<'_> {
    // Parse the digits, not only their numeric value. The SDK preserves
    // leading zeros and supports literals longer than a primitive integer.
    pub(super) fn sdk_bytes(&mut self, name: &str, args: &[&E]) -> Res<Expr> {
        let bytes = match args {
            [] if name == "bytes" => Vec::new(),
            [array @ E::Array(_)] => return self.array_literal(name, array, None),
            [E::Lit(syn::ExprLit {
                lit: syn::Lit::Int(n),
                ..
            })] if n.suffix().is_empty() => {
                let text = n.to_string().replace('_', "");
                let (radix, width, digits) = if let Some(rest) = text.strip_prefix("0x") {
                    (16, 2, rest)
                } else if let Some(rest) = text.strip_prefix("0b") {
                    (2, 8, rest)
                } else {
                    return Err("byte literals need 0x or 0b, or use an array".into());
                };
                if digits.len() > 65536 * width {
                    return Err("byte literal exceeds 65536 bytes".into());
                }
                digits
                    .as_bytes()
                    .rchunks(width)
                    .rev()
                    .map(|chunk| {
                        // syn has already validated the radix and digits.
                        u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), radix).unwrap()
                    })
                    .collect()
            }
            _ => {
                return Err(format!(
                    "use {name}!(&env, [1, 2]) or {name}!(&env, 0x0102)"
                ))
            }
        };
        let ty = if name == "bytes" {
            Ty::Bytes
        } else {
            Ty::BytesN(bytes.len() as u32)
        };
        Ok(Expr::call(Op::Data(bytes), vec![], ty))
    }

    pub(super) fn splice(&mut self, input: Expr, m: &syn::ExprMethodCall) -> Res<Code> {
        count(&m.method.to_string(), m.args.len(), 2)?;
        let index = self.expr(&m.args[0], Some(&Ty::U32))?;
        if m.method == "copy_from_slice" {
            let source = self.array_literal("bytesn", &m.args[1], None)?;
            let [Step::Call(Call {
                op: Op::Data(data), ..
            })] = source.code.as_slice()
            else {
                return Err("copy_from_slice requires a byte literal".into());
            };
            return Ok(Expr::call(Op::CopyBytes(data.clone()), vec![input, index], Ty::Bytes).code);
        }
        let bytes = if m.method == "insert_from_bytes" {
            self.expr(&m.args[1], Some(&Ty::Bytes))?
        } else {
            self.array_literal("bytes", &m.args[1], None)?
        };
        let mut code = vec![];
        let i = self.save(index, &mut code);
        let data = self.save(bytes, &mut code);
        let len = host_expr("bytes_len", vec![input.clone()], Ty::U32);
        let left = host_expr(
            "bytes_slice",
            vec![input.clone(), Expr::literal(Ty::U32, 0), i.clone()],
            Ty::Bytes,
        );
        let right = host_expr("bytes_slice", vec![input, i, len], Ty::Bytes);
        let first = host_expr("bytes_append", vec![left, data], Ty::Bytes);
        code.extend(host_expr("bytes_append", vec![first, right], Ty::Bytes).code);
        Ok(code)
    }

    pub(super) fn fixed_buffer(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        count("to_buffer", m.args.len(), 0)?;
        let Some(syn::GenericArgument::Const(bound)) = m
            .turbofish
            .as_ref()
            .filter(|p| p.args.len() == 1)
            .and_then(|p| p.args.first())
        else {
            return Err("provide a fixed buffer size with to_buffer::<N>()".into());
        };
        let value = self.expr(&m.receiver, Some(&Ty::Bytes))?;
        let mut code = vec![];
        let saved = self.save(value, &mut code);
        let len = host_expr("bytes_len", vec![saved.clone()], Ty::U32);
        let fits = self.arithmetic("<=", len, Expr::literal(Ty::U32, unsigned(bound)?))?;
        code.extend(Expr::call(Op::Assert, vec![fits], Ty::Void).code);
        code.push(Step::Drop);
        code.extend(saved.code);
        Ok(Expr {
            ty: Ty::Bytes,
            code,
        })
    }

    pub(super) fn copy_into_slice(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        count("copy_into_slice", m.args.len(), 1)?;
        let E::Reference(syn::ExprReference {
            mutability: Some(_),
            expr,
            ..
        }) = &m.args[0]
        else {
            return Err("copy_into_slice expects &mut array".into());
        };
        let name = path(expr)?;
        let Some(&(index, true)) = self.names.get(&name) else {
            return Err(format!("use let mut {name} for the destination"));
        };
        let dest = &self.locals[index as usize];
        if self.spec || !matches!(dest, Ty::BytesN(_)) {
            return Err(
                "copy_into_slice writes a fixed-size byte array in the function body".into(),
            );
        }
        let dest = dest.clone();
        let mut input = self.expr(&m.receiver, None)?;
        if input.ty == Ty::String {
            input = host_expr("string_to_bytes", vec![input], Ty::Bytes);
        }
        let value = input.expect(&Ty::Bytes)?;
        let mut code = Expr::call(Op::Convert, vec![value], dest).code;
        code.push(Step::Set(index));
        code.extend(Expr::void().code);
        Ok(Expr { ty: Ty::Void, code })
    }
}
