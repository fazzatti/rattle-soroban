//! A rarely used union decoder can be the only reason every invocation
//! pays to import vec_len. When both comparison and bulk construction
//! already exist, compare with prefixes of length zero, one and two.
//! Only validated scalar words ever enter a nonempty prefix.
use super::*;
use I::I32Const as P;

fn unrelocated(checks: &[(usize, u32)], pc: usize) -> bool {
    checks.binary_search_by_key(&pc, |&(at, _)| at).is_err()
}

// Require one physical call. Logical helper indices can have the very
// same number as a host import until relocation.
fn only_site(adapters: &[Adapter], target: u32) -> Option<usize> {
    let mut site = None;
    for (i, body) in adapters.iter().enumerate() {
        for (pc, op) in body.ops.iter().enumerate() {
            if !matches!(op, I::Call(n) if *n == target) || !unrelocated(&body.checks, pc) {
                continue;
            }
            if site.replace(i).is_some() {
                return None;
            }
        }
    }
    site
}

struct Shape<'a> {
    cases: &'a Cases,
    labels: Vec<i64>,
    payload: usize,
    checker: u32,
}

fn shape<'a>(defs: &'a Defs, layout: &Layout, id: usize, body: &Adapter) -> Option<Shape<'a>> {
    let Helper::Packed(call) = &layout.helpers[id] else {
        return None;
    };
    let cases = cases(defs, &call.ret)?;
    if call.op != Op::Check || layout.uses[id] != 1 || !(2..=6).contains(&cases.len()) {
        return None;
    }
    let mut labels = Vec::new();
    let mut field = None;
    for (i, (name, fields)) in cases.iter().enumerate() {
        labels.push(
            Symbol::try_from_small_str(name)
                .ok()?
                .to_val()
                .get_payload() as i64,
        );
        match fields.as_slice() {
            [] => {}
            [ty] if field.is_none() && records::word(ty) => field = Some((i, ty)),
            _ => return None,
        }
    }
    // Reuse the original checked field's logical call and use count.
    let (payload, ty) = field?;
    let &(_, checker) = body.checks.first()?;
    (body.checks.len() == 1
        && matches!(&layout.helpers[checker as usize],
        Helper::Typed(c) if c.op == Op::Check && c.args == std::slice::from_ref(ty)
            && &c.ret == ty))
    .then_some(Shape {
        cases,
        labels,
        payload,
        checker,
    })
}

impl Pool {
    pub(in crate::soroban::backend) fn fold_union_length(
        &mut self,
        program: &Program,
        layout: &mut Layout,
        adapters: &mut [Adapter],
        spaces: &[Space],
    ) {
        if self.scratch.len() < 16
            || !self.hosts.contains(&"obj_cmp")
            || !self.hosts.contains(&"vec_new_from_linear_memory")
            || spaces.iter().any(|s| s.observes_handles)
            || layout.helpers.iter().any(|h| {
                matches!(h,
                Helper::Typed(Call {op: Op::Host(n) | Op::ExplicitHost(n), ..})
                    if n.contains("linear_memory"))
            })
        {
            return;
        }
        let Some(index) = self.hosts.iter().position(|n| *n == "vec_len") else {
            return;
        };
        let Some(id) = only_site(adapters, index as u32) else {
            return;
        };
        let Some(plan) = shape(&program.defs, layout, id, &adapters[id]) else {
            return;
        };
        let mut body = Body::new(self, layout, &program.defs, 1);
        body.prefix_arity(&plan);
        adapters[id] = body.finish(1);

        // No instruction changed position in any other adapter. Only
        // host calls above the removed import need their indices shifted.
        self.hosts.remove(index);
        for adapter in adapters {
            for (pc, op) in adapter.ops.iter_mut().enumerate() {
                if let I::Call(n) = op {
                    if unrelocated(&adapter.checks, pc) {
                        debug_assert_ne!(*n, index as u32);
                        *n -= u32::from(*n > index as u32);
                    }
                }
            }
        }
    }
}

impl Body<'_> {
    // Lexicographic comparison with an exact prefix can only inspect
    // that prefix. Even a huge trailing value is never compared.
    fn same_prefix(&mut self, ptr: usize, count: usize) {
        self.ops(&[G(0), K(u32val(ptr)), K(u32val(count))]);
        self.host("vec_new_from_linear_memory");
        self.host("obj_cmp");
        self.ops(&[I::I64Eqz]);
    }

    fn prefix_arity(&mut self, shape: &Shape<'_>) {
        self.check(0, &Ty::Vec(Box::new(Ty::Val)));
        self.same_prefix(0, 0);
        self.trap_if();

        let tag = self.temp();
        let index = self.temp();
        self.ops(&[G(0), K(u32val(0))]);
        self.host("vec_get");
        self.ops(&[S(tag)]);
        self.check(tag, &Ty::Symbol);
        // Only exact canonical immediate words bypass the SDK lookup.
        // Boxed aliases, noncanonical small symbols and unknown names
        // still take the original host path, including Value/MissingValue.
        for (i, &label) in shape.labels.iter().enumerate() {
            self.ops(&[
                G(tag),
                K(label),
                I::I64Eq,
                I::If(Block::Result(I64)),
                K(u32val(i)),
                I::Else,
            ]);
        }
        let names = self.names(shape.cases.keys());
        self.ops(&[G(tag), K(u32val(names)), K(u32val(shape.cases.len()))]);
        self.host("symbol_index_in_linear_memory");
        for _ in &shape.labels {
            self.ops(&[I::End]);
        }
        self.ops(&[
            S(index),
            G(index),
            I::I32WrapI64,
            P(4),
            I::I32Ne,
            G(index),
            K(u32val(shape.cases.len() - 1)),
            I::I64GtU,
            I::I32Or,
        ]);
        self.trap_if();

        let base = self.imports.values(2);
        self.ops(&[P(base as i32), G(tag), I::I64Store(WORD)]);
        self.same_prefix(base, 1);
        // Trap on a singleton with a required payload or on any extra
        // member of a unit case. The remaining read is now in bounds.
        let payload = K(u32val(shape.payload));
        self.ops(&[G(index), payload.clone(), I::I64Eq, I::I32Eq]);
        self.trap_if();
        self.ops(&[
            G(index),
            payload,
            I::I64Eq,
            I::If(Block::Empty),
            P((base + 8) as i32),
            G(0),
            K(u32val(1)),
        ]);
        self.host("vec_get");
        self.code.checks.push((self.code.ops.len(), shape.checker));
        self.ops(&[I::Call(shape.checker), I::I64Store(WORD)]);
        self.same_prefix(base, 2);
        self.ops(&[I::I32Eqz]);
        self.trap_if();
        self.ops(&[I::End, G(index)]);
    }
}
