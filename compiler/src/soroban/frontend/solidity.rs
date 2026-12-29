//! Alloy static records are local values. Each field occupies an entire
//! big-endian ABI word, so the canonical representation can remain a byte
//! object until arithmetic is requested.
use super::*;
use calls::host_expr;
use expr::select;
use slices::{compare, num};

fn bytes(value: Expr, lo: u32, hi: u32) -> Expr {
    host_expr("bytes_slice", vec![value, num(lo), num(hi)], Ty::Bytes)
}

pub(super) fn project(base: Expr, at: usize, ty: Ty) -> Expr {
    let start = 32 * at as u32;
    bytes(base.array_view(Ty::Bytes), start, start + 32).array_view(ty)
}

pub(super) fn pack(record: Ty, fields: impl Iterator<Item = Expr>) -> Expr {
    fields
        .map(|x| x.array_view(Ty::Bytes))
        .reduce(|a, b| host_expr("bytes_append", vec![a, b], Ty::Bytes))
        .unwrap()
        .array_view(record)
}

impl Scope<'_> {
    pub(super) fn sol_decode(&mut self, name: &str, fields: &Fields, args: Args) -> Res<Expr> {
        count("abi_decode", args.len(), 1)?;
        let input = self.expr(args[0], None)?;
        let data = if matches!(input.ty.sequence(), Some((Ty::U8, _))) {
            arrays::view(input)
        } else if matches!(input.ty, Ty::BytesN(_)) {
            input
        } else {
            return Err("abi_decode expects a byte slice".into());
        };
        let mut code = vec![];
        let data = self.save(data.expect(&Ty::Bytes)?, &mut code);
        let len = host_expr("bytes_len", vec![data.clone()], Ty::U32);
        let width = fields.len() as u32 * 32;
        let ty = Ty::SolStruct(name.to_owned());
        let outcome = ty.clone().outcome(Some(&Ty::OpaqueError), self.defs);
        // SolValue::abi_decode accepts trailing bytes. In the failure
        // branch do not take even the first word from a short input.
        let value = bytes(data, 0, width).array_view(ty);
        let selected = select(
            compare(">=", len, num(width)),
            outcomes::wrap(value, &outcome),
            outcomes::absent(None, &outcome),
        );
        Ok(pattern::append(code, selected))
    }

    pub(super) fn sol_record(
        &mut self,
        key: String,
        fields: &Fields,
        e: &syn::ExprStruct,
    ) -> Res<Expr> {
        let mut code = vec![];
        let mut values = BTreeMap::new();
        for field in &e.fields {
            let syn::Member::Named(id) = &field.member else {
                return Err("use named sol! fields".into());
            };
            let (_, ty) = fields
                .iter()
                .find(|(name, _)| id == name)
                .ok_or_else(|| format!("unknown field {id} on {key}"))?;
            let value = self.expr(&field.expr, Some(ty))?;
            // Evaluate once in Rust expression order, then serialize in
            // the declaration's ABI order, including struct updates.
            if values
                .insert(id.to_string(), self.save(value, &mut code))
                .is_some()
            {
                return Err(format!("duplicate field {id}"));
            }
        }
        let record = Ty::SolStruct(key.clone());
        if let Some(tail) = &e.rest {
            let rest = self.expr(tail, Some(&record))?;
            let base = self.save(rest, &mut code);
            for (i, (id, t)) in fields.iter().enumerate() {
                values
                    .entry(id.clone())
                    .or_insert_with(|| project(base.clone(), i, t.clone()));
            }
        }
        count(&key, values.len(), fields.len())?;
        let result = pack(
            record,
            fields.iter().map(|(k, _)| values.remove(k).unwrap()),
        );
        Ok(pattern::append(code, result))
    }

    pub(super) fn sol_math(&mut self, op: &str, left: Expr, right: Expr) -> Res<Expr> {
        let mut code = vec![];
        let number = |x: Expr| {
            host_expr(
                "u256_val_from_be_bytes",
                vec![x.array_view(Ty::Bytes)],
                Ty::U256,
            )
        };
        if matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=") {
            return self.arithmetic(op, number(left), number(right));
        }
        let x = self.save(number(left), &mut code);
        let y = self.save(number(right), &mut code);
        // Alloy uses ruint, whose + and - wrap even with overflow
        // checks enabled. Keep every individual host operation in range.
        let top = Expr::literal(Ty::U256, ethnum::U256::MAX);
        let one = Expr::literal(Ty::U256, 1);
        let a = |op: &str, x: Expr, y: Expr| {
            Expr::call(Op::Arithmetic(op.into()), vec![x, y], Ty::U256)
        };
        let value = match op {
            "+" => {
                let room = self.save(a("-", top, y.clone()), &mut code);
                select(
                    compare(">", x.clone(), room.clone()),
                    a("-", a("-", x.clone(), room), one),
                    a("+", x, y),
                )
            }
            "-" => {
                let diff = a("-", y.clone(), x.clone());
                select(
                    compare("<", x.clone(), y.clone()),
                    a("-", top, a("-", diff, one)),
                    a("-", x, y),
                )
            }
            _ => return Err("use + or - for modular uint256 arithmetic".into()),
        };
        let word = host_expr("u256_val_to_be_bytes", vec![value], Ty::Bytes);
        Ok(pattern::append(code, word.array_view(Ty::SolUint256)))
    }
}
