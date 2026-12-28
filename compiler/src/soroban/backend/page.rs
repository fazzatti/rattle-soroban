//! Delay the first 64 KiB until an operation really needs a byte.
//! Keep short storage keys and immutable checked records in host values on
//! getter paths. The ordinary bulk constructors remain available on writes.
use super::*;
use adapters::u32val;
use I::{I32Const as P, I64Const as K, LocalGet as G};

pub(super) fn plan(
    defs: &Defs,
    layout: &Layout,
    adapters: &[Adapter],
    total: usize,
) -> BTreeSet<Ty> {
    // This plan needs a bounded, compiler-private page. Array operations
    // may be read directly by the method, outside of an adapter.
    if total > 1024
        || adapters.iter().any(|a| !a.dynamic.is_empty())
        || layout.helpers.iter().any(|h| match h {
            Helper::ArrayInput | Helper::Window(_) => true,
            Helper::Buffer(c) => !matches!(
                c.op,
                Op::Storage(..) | Op::Field(_) | Op::Variant(_) | Op::Pack(_)
            ),
            Helper::Typed(c) => {
                matches!(&c.op, Op::Host(s) if s.contains("linear_memory"))
                    || matches!(c.args.first(), Some(Ty::Array(..)))
            }
            _ => false,
        })
    {
        return BTreeSet::new();
    }
    let views = page_views::eligible(layout, defs);
    let fields = layout
        .helpers
        .iter()
        .filter(|h| {
            matches!(h,
        Helper::Buffer(Call {op: Op::Field(_), args, ..}) if views.contains(&args[0]))
        })
        .count();
    if fields >= 3 {
        views
    } else {
        BTreeSet::new()
    }
}

fn initialize(bytes: &[u8]) -> Adapter {
    // A public method can also be called as an ordinary Rust helper.
    let mut ops = vec![
        I::MemorySize(0),
        I::I32Eqz,
        I::If(Block::Empty),
        P(1),
        I::MemoryGrow(0),
        P(-1),
        I::I32Eq,
        I::If(Block::Empty),
        I::Unreachable,
        I::End,
    ];
    // The new page is zeroed. Initialize constants and slice tables
    // exactly once, preserving every address and all the zero-filled gaps.
    for (i, chunk) in bytes.chunks(8).enumerate() {
        if chunk.iter().any(|b| *b != 0) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            ops.extend([
                P((i * 8) as i32),
                K(i64::from_le_bytes(word)),
                I::I64Store(w::MemArg {
                    offset: 0,
                    align: 3,
                    memory_index: 0,
                }),
            ]);
        }
    }
    ops.extend([I::End, K(2)]);
    Adapter {
        ops,
        ..Adapter::default()
    }
}

fn host(pool: &mut Pool, name: &'static str) -> I<'static> {
    let id = pool
        .hosts
        .iter()
        .position(|s| *s == name)
        .unwrap_or_else(|| {
            pool.hosts.push(name);
            pool.hosts.len() - 1
        });
    I::Call(id as u32)
}

fn short_vector(pool: &mut Pool, body: &mut Adapter, count: usize) {
    let old = std::mem::take(&mut body.ops);
    let ops = &mut body.ops;
    ops.extend([I::MemorySize(0), I::If(Block::Result(I64))]);
    ops.extend(old);
    ops.extend([
        I::Else,
        K(u32val(0)),
        K(u32val(0)),
        host(pool, "vec_new_from_linear_memory"),
    ]);
    for id in 0..count {
        ops.extend([G(id as u32), host(pool, "vec_push_back")]);
    }
    ops.push(I::End);
}

fn needs_page(pool: &Pool, body: &Adapter, view: bool) -> bool {
    body.ops.iter().enumerate().any(|(pc, op)| match op {
        I::Call(id)
            if body
                .checks
                .binary_search_by_key(&pc, |&(at, _)| at)
                .is_err() =>
        {
            let name = pool.hosts[*id as usize];
            name.contains("linear_memory")
                && !(view && name == "sparse_map_unpack_to_linear_memory")
        }
        I::I32Load(_)
        | I::I32Load8U(_)
        | I::I32Load16U(_)
        | I::I32Store(_)
        | I::I32Store8(_)
        | I::I64Load(_)
        | I::I64Load8U(_)
        | I::I64Load16U(_)
        | I::I64Load32U(_)
        | I::I64Load32S(_)
        | I::I64Store(_)
        | I::I64Store8(_)
        | I::I64Store16(_)
        | I::I64Store32(_)
        | I::MemoryCopy { .. } => true,
        _ => false,
    })
}

pub(super) struct Dependencies<'a> {
    name: &'a str,
    methods: BTreeSet<&'a str>,
    helpers: Vec<usize>,
}

impl<'a> Dependencies<'a> {
    pub(super) fn of(method: &'a Method, uses: &[usize], before: &[usize]) -> Self {
        let helpers = uses
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (*n > before.get(i).copied().unwrap_or(0)).then_some(i))
            .collect();
        let mut result = Self {
            name: &method.name,
            methods: BTreeSet::new(),
            helpers,
        };
        result.scan(&method.code);
        result
    }

    fn scan(&mut self, code: &'a [Step]) {
        for step in code {
            match step {
                Step::Invoke(name) => {
                    self.methods.insert(name);
                }
                Step::Block(block) => self.scan(block),
                Step::Bounded(a, b, _) | Step::If(a, b) | Step::While(a, b) => {
                    self.scan(a);
                    self.scan(b);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn install<'a>(
    pool: &mut Pool,
    layout: &mut Layout,
    adapters: &mut [Adapter],
    init: u32,
    roots: &[Dependencies<'a>],
) -> BTreeSet<&'a str> {
    let mut required = vec![false; adapters.len()];
    for (i, (helper, body)) in layout.helpers.iter().zip(adapters.iter_mut()).enumerate() {
        if let Helper::Vector(n @ (1 | 2)) = helper {
            short_vector(pool, body, *n);
            continue;
        }
        let view = matches!(helper, Helper::Buffer(Call {op: Op::Storage(..),ret: Ty::Option(t),..}) if layout.page_views.contains(t));
        required[i] = needs_page(pool, body, view);
    }
    // Close over indirect adapter calls, then the Rust call graph. Count
    // both sides of every branch. Cycles converge since sets only grow.
    loop {
        let mut changed = false;
        for (i, body) in adapters.iter().enumerate() {
            if !required[i] && body.checks.iter().any(|&(_, id)| required[id as usize]) {
                required[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut warm = BTreeSet::new();
    loop {
        let before = warm.len();
        for root in roots {
            if root.helpers.iter().any(|&id| required[id]) || !root.methods.is_disjoint(&warm) {
                warm.insert(root.name);
            }
        }
        if before == warm.len() {
            break;
        }
    }
    layout.uses[init as usize] = warm.len();
    adapters[init as usize] = initialize(&pool.data);
    pool.data.clear();
    warm
}

// Resolve once after relocation. An import or a different retained
// adapter can be a valid call target but cannot initialize this page.
pub(super) fn target(layout: &Layout, initializer: Option<u32>) -> Res<Option<u32>> {
    let Some(id) = initializer else {
        return Ok(None);
    };
    let Some(&Binding::Call(target)) = layout.bindings.get(id as usize) else {
        return Err("missing memory initializer".into());
    };
    let helper = target
        .checked_sub(layout.imports)
        .and_then(|slot| layout.retained.get(slot as usize));
    if helper != Some(&(id as usize)) {
        return Err("misdirected memory initializer".into());
    }
    Ok(Some(target))
}

pub(super) fn emit(target: u32, func: &mut locals::Emitter, labels: &mut Labels) {
    labels.sites.push(Site {
        at: func.position(),
        action: Action::Initialize(target),
    });
    func.instruction(&I::Call(target)).instruction(&I::Drop);
}

#[cfg(test)]
#[path = "../../../tests/internal/page.rs"]
mod tests;
