//! Row views have the same logical elements as the flat slice. Build
//! the opposite representation on write-through, retaining complete
//! rows only. Source locals are read once before constructing a view.
use super::*;

pub(super) fn bounded(n: u32) -> Res<()> {
    if n > 64 {
        return Err("a row view needs a capacity of at most 64 rows".into());
    }
    Ok(())
}

pub(in super::super) fn group(flat: &Expr, target: &Ty, count: Expr) -> Expr {
    let (row, n) = target.sequence().unwrap();
    let (_, width) = row.array().unwrap();
    let value =
        |i: u32| segment(flat, num(i * width), num((i + 1) * width)).array_view(row.clone());
    if target.array().is_some() {
        return arrays::pack(row.clone(), (0..n).map(value).collect());
    }
    let vec = Ty::Vec(Box::new(row.clone()));
    let empty = host_expr("vec_new", vec![], vec.clone());
    let mut out = empty.clone();
    for i in 0..n {
        let one = arrays::view(arrays::pack(row.clone(), vec![value(i)]));
        let part = select(compare("<", num(i), count.clone()), one, empty.clone());
        // Start with the first immutable part. The empty constructor
        // still represents zero capacity or an absent row.
        out = if i == 0 {
            part
        } else {
            host_expr("vec_append", vec![out, part], vec.clone())
        };
    }
    out.array_view(target.clone())
}

pub(in super::super) fn flatten(rows: &Expr) -> Expr {
    let (row, n) = rows.ty.sequence().unwrap();
    let (elem, width) = row.array().unwrap();
    let (prefix, target) = if *elem == Ty::U8 {
        ("bytes", Ty::Bytes)
    } else {
        ("vec", Ty::Vec(Box::new(elem.clone())))
    };
    let empty = host_expr(&format!("{prefix}_new"), vec![], target.clone());
    let mut out = empty.clone();
    for i in 0..n {
        let read = item(rows.clone(), num(i)).array_view(target.clone());
        let part = if rows.ty.array().is_some() {
            read
        } else {
            select(compare("<", num(i), len(rows)), read, empty.clone())
        };
        // Copying a first row into an empty object cannot change its
        // contents. Later writes already copy their own destination.
        out = if i == 0 {
            part
        } else {
            host_expr(&format!("{prefix}_append"), vec![out, part], target.clone())
        };
    }
    out.array_view(Ty::Slice(Box::new(elem.clone()), n * width))
}

impl Scope<'_> {
    pub(in super::super) fn flattened_view(
        &mut self,
        m: &syn::ExprMethodCall,
        exclusive: bool,
    ) -> Res<(Option<u32>, Expr)> {
        count("as_flattened", m.args.len(), 0)?;
        if m.turbofish.is_some() {
            return Err("as_flattened infers the row type".into());
        }
        let mut code = vec![];
        let (rows, owner) = self.slice_source(m, exclusive, &mut code)?;
        let (row, cap) = rows.ty.sequence().unwrap();
        let (_, width) = row.array().ok_or("expected a slice of fixed arrays")?;
        arrays::bounded(width)?;
        bounded(cap)?;
        Ok((owner, pattern::append(code, flatten(&rows))))
    }
}
