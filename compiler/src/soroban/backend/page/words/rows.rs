//! Small immutable arrays in an otherwise page-backed module. An invocation
//! either starts its page before the method body or stays in globals throughout.
//! A warm method can share exactly the same adapters as a cold method.
use super::*;

const WORDS: usize = 6;
const MIN_SAVED: usize = 4;

#[derive(Clone, Copy)]
enum Row {
    Pack(usize),
    Read,
}

// Require the complete store pattern. In particular a byte array has a
// tagged word per element, and no constructor here writes a compact buffer.
fn row(helper: &Helper, body: &Adapter) -> Option<Row> {
    let Helper::Buffer(c) = helper else {
        return None;
    };
    if !body.checks.is_empty() || !body.dynamic.is_empty() {
        return None;
    }
    let width = match &c.op {
        Op::Host(name) if matches!(name.as_str(), "vec_get" | "bytes_get") => {
            // Keep the original index check and computed byte address.
            return matches!(body.ops.as_slice(), [
                G(1), K(0xffff_ffff), I::I64Or, G(0), I::I64GeU,
                I::If(Block::Empty), I::Unreachable, I::End,
                G(0), G(1), K(32), I::I64ShrU, K(3), I::I64Shl, I::I64Add, I::I32WrapI64,
                I::I64Load(arg),
            ] if arg.offset == 0 && arg.memory_index == 0)
            .then_some(Row::Read);
        }
        Op::Pack(keys) if keys.is_empty() => c.args.len(),
        Op::Data(bytes) if c.args.is_empty() => bytes.len(),
        _ => return None,
    };
    let ptr = c.args.len() as u32;
    let (G(ret), stores) = body.ops.split_last()? else {
        return None;
    };
    if !(1..=WORDS).contains(&width) || *ret != ptr || stores.len() != width * 4 {
        return None;
    }
    for (i, store) in stores.chunks_exact(4).enumerate() {
        if !matches!(store, [G(dst),I::I32WrapI64,G(_) | K(_),I::I64Store(arg)]
            if *dst == ptr && arg.memory_index == 0 && arg.offset == i as u64 * 8)
        {
            return None;
        }
    }
    Some(Row::Pack(width))
}

// A loop is harmless for the short-vector bound if its sole vector
// constructor is the method's final tuple. Follow calls inside adapters
// as well, so a nested tuple in a loop cannot escape the bound.
fn vector_users(layout: &Layout, bodies: &[Adapter]) -> Vec<bool> {
    let mut users: Vec<_> = layout
        .helpers
        .iter()
        .map(|h| matches!(h, Helper::Vector(_)))
        .collect();
    loop {
        let mut changed = false;
        for (id, body) in bodies.iter().enumerate() {
            if !users[id] && body.checks.iter().any(|&(_, child)| users[child as usize]) {
                users[id] = true;
                changed = true;
            }
        }
        if !changed {
            return users;
        }
    }
}

fn terminal(method: &Method, root: &Dependencies<'_>, layout: &Layout, users: &[bool]) -> bool {
    let Some(Step::Call(last)) = method.code.last() else {
        return false;
    };
    let mut sites = root.helpers.iter().filter(|&&(id, _)| users[id]);
    matches!(sites.next(), Some(&(id, 1))
        if sites.next().is_none()
            && matches!(&layout.helpers[id],Helper::Typed(c) if c == last)
            && matches!(&last.op,Op::Pack(keys) if keys.is_empty())
            && matches!(last.ret,Ty::Tuple(_)))
}

// Destination offsets come from the complete allocation plan, including
// padded loop iterations. A helper used at multiple sites must honor the
// descriptor it was passed, even across two adjacent equal-width rows.
fn writer(body: &mut Adapter, base: usize, slots: &BTreeSet<usize>) {
    let ret = body.ops.pop().unwrap();
    let stores = std::mem::take(&mut body.ops);
    let ops = &mut body.ops;
    ops.extend([I::MemorySize(0), I::If(Block::Empty)]);
    ops.extend_from_slice(&stores);
    ops.push(I::Else);
    for &slot in slots {
        ops.extend([
            ret.clone(),
            I::I32WrapI64,
            P((base + slot * 8) as i32),
            I::I32Eq,
            I::If(Block::Empty),
        ]);
        for (i, store) in stores.chunks_exact(4).enumerate() {
            ops.extend([store[2].clone(), I::GlobalSet((slot + i) as u32)]);
        }
        ops.push(I::Else);
    }
    ops.push(I::Unreachable);
    ops.extend(std::iter::repeat_n(I::End, slots.len() + 1));
    ops.push(ret);
}

fn reader(base: usize, words: usize) -> Adapter {
    let mut body = dispatch(words);
    body.ops.splice(
        0..0,
        [
            I::MemorySize(0),
            I::If(Block::Empty),
            G(0),
            I::I32WrapI64,
            I::I64Load(w::MemArg {
                offset: 0,
                align: 3,
                memory_index: 0,
            }),
            I::Return,
            I::End,
            G(0),
            K(base as i64),
            I::I64Sub,
            I::LocalSet(0),
        ],
    );
    body
}

pub(in crate::soroban::backend) fn mixed<'a>(
    program: &Program,
    pool: &Pool,
    layout: &mut Layout,
    bodies: &mut Vec<Adapter>,
    roots: &[Dependencies<'a>],
    total: usize,
    spaces: &[linear::Space],
) -> Option<Selection<'a>> {
    // Leave all earlier plans alone. A raw address or a guest-to-guest
    // call could outlive a change from a cold to a warm representation.
    if pool.numeric_reads
        || pool.shared_codec
        || pool.wide_reads
        || !layout.globals.is_empty()
        || !layout.page_views.is_empty()
        || roots.len() < MIN_SAVED
        || roots.len() != spaces.len()
        || roots.len() != program.methods.len()
        || roots.iter().any(|r| !r.methods.is_empty())
        || spaces
            .iter()
            .any(|s| s.observes_handles || !s.inputs.is_empty())
        || pool.data.iter().any(|&b| b != 0)
        || bodies.iter().any(|b| !b.dynamic.is_empty())
        || !pool.hosts.contains(&"vec_new_from_linear_memory")
        || !pool.hosts.iter().all(|&name| {
            matches!(
                name,
                "vec_new_from_linear_memory" | "vec_get" | "obj_from_u64" | "obj_to_u64"
            )
        })
        || layout
            .helpers
            .iter()
            .zip(bodies.iter())
            .any(|(h, b)| cached_pair(h, b) || matches!(h, Helper::ScratchRead | Helper::Page))
    {
        return None;
    }
    let base = pool.data.len().next_multiple_of(8);
    if base + spaces.iter().map(linear::Space::bytes).max()? != total
        || select(program, pool, layout, bodies, roots, total, spaces).is_some()
    {
        return None;
    }

    // Probe the existing page planner without changing any instructions.
    // Only replace a complete reader or writer with a memory-free stand-in.
    let rows: Vec<_> = layout
        .helpers
        .iter()
        .zip(bodies.iter())
        .map(|(h, b)| row(h, b))
        .collect();
    let users = vector_users(layout, bodies);
    let trial: Vec<_> = roots
        .iter()
        .zip(spaces)
        .zip(&program.methods)
        .map(|((r, s), m)| Dependencies {
            name: r.name,
            methods: Vec::new(),
            helpers: r.helpers.clone(),
            direct_load: r.direct_load
                || s.bytes() > WORDS * 8
                || (s.bytes() == 0 && r.helpers.iter().any(|&(id, _)| rows[id].is_some())),
            repeats: r.repeats && !terminal(m, r, layout, &users),
        })
        .collect();
    let masked: Vec<_> = bodies
        .iter()
        .zip(&rows)
        .map(|(b, kind)| {
            if kind.is_some() {
                Adapter::default()
            } else {
                Adapter {
                    locals: b.locals,
                    ops: b.ops.clone(),
                    checks: b.checks.clone(),
                    dynamic: b.dynamic.clone(),
                }
            }
        })
        .collect();
    let plan = select(program, pool, layout, &masked, &trial, total, spaces)?;
    let mut edits = BTreeMap::<usize, BTreeSet<usize>>::new();
    let mut words = 0;
    let mut saved = 0;
    for (r, s) in roots.iter().zip(spaces) {
        if plan.warm.contains(r.name) || s.bytes() == 0 {
            continue;
        }
        if program.defs.functions[r.name].public
            && r.name != "__constructor"
            && r.helpers
                .iter()
                .any(|&(id, _)| matches!(rows[id], Some(Row::Read)))
        {
            saved += 1;
        }
        words = words.max(s.bytes() / 8);
        for &(id, _) in &r.helpers {
            let Some(kind) = rows[id] else { continue };
            let slots = edits.entry(id).or_default();
            if let Row::Pack(n) = kind {
                let mut site = 0;
                while let Some((start, width)) = s.allocation(site) {
                    if width == n {
                        slots.insert(start / 8);
                    }
                    site += 1;
                }
            }
        }
    }
    // No secondary adapter can read a private slot indirectly. Bound both
    // the number of new globals and the amount of duplicated writer code.
    if saved < MIN_SAVED
        || !(1..=WORDS).contains(&words)
        || edits.len() > 8
        || !edits
            .keys()
            .any(|&id| matches!(rows[id], Some(Row::Pack(_))))
        || edits.iter().any(|(&id, slots)| {
            matches!(rows[id], Some(Row::Pack(n))
                if slots.is_empty() || slots.iter().any(|&s| s + n > words))
        })
        || bodies
            .iter()
            .any(|b| b.checks.iter().any(|&(_, id)| rows[id as usize].is_some()))
    {
        return None;
    }
    layout.globals.resize(words, 0);
    for (id, slots) in edits {
        match rows[id].unwrap() {
            Row::Pack(_) => writer(&mut bodies[id], base, &slots),
            Row::Read => {
                let target = layout.intern(Helper::ScratchRead);
                let b = &mut bodies[id];
                b.ops.pop();
                b.ops.push(I::I64ExtendI32U);
                b.checks.push((b.ops.len(), target));
                b.ops.push(I::Call(target));
            }
        }
    }
    bodies.push(reader(base, words));
    Some(plan)
}

#[cfg(test)]
#[path = "../../../../../tests/internal/mixed_words.rs"]
mod tests;
