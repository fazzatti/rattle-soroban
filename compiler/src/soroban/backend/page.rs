//! Delay the first 64 KiB until an operation really needs a byte.
//! Keep short storage keys and immutable checked records in host values on
//! getter paths. The ordinary bulk constructors remain available on writes.
use super::*;
use adapters::u32val;
use I::{I32Const as P, I64Const as K, LocalGet as G};

mod words;
pub(super) use words::mixed;
pub(super) use words::{private_words, Sites};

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

pub(super) fn initialize(bytes: &[u8]) -> Adapter {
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
    let bulk = !old.is_empty();
    if bulk {
        ops.extend([I::MemorySize(0), I::If(Block::Result(I64))]);
        ops.extend(old);
        ops.push(I::Else);
    }
    if pool.hosts.contains(&"vec_new") {
        ops.push(host(pool, "vec_new"));
    } else {
        ops.extend([
            K(u32val(0)),
            K(u32val(0)),
            host(pool, "vec_new_from_linear_memory"),
        ]);
    }
    for id in 0..count {
        ops.extend([G(id as u32), host(pool, "vec_push_back")]);
    }
    if bulk {
        ops.push(I::End);
    }
}

fn touches(pool: &Pool, body: &Adapter, view: bool, pc: usize) -> bool {
    match &body.ops[pc] {
        I::Call(id)
            if body
                .checks
                .binary_search_by_key(&pc, |&(at, _)| at)
                .is_err() =>
        {
            let name = pool.hosts[*id as usize];
            if !name.contains("linear_memory")
                || (view && name == "sparse_map_unpack_to_linear_memory")
            {
                return false;
            }
            // An empty bulk constructor can read the empty range at
            // offset zero even before any page has been allocated.
            let zero = u32val(0);
            if matches!(
                name,
                "map_new_from_linear_memory" | "sparse_map_new_from_linear_memory"
            ) {
                return !matches!(&body.ops[..pc],
                    [.., K(keys), K(vals), K(len)] if (*keys,*vals,*len) == (zero,zero,zero));
            }
            !(matches!(
                name,
                "vec_new_from_linear_memory"
                    | "bytes_new_from_linear_memory"
                    | "symbol_new_from_linear_memory"
                    | "string_new_from_linear_memory"
            ) && matches!(&body.ops[..pc], [.., K(ptr), K(len)] if *ptr == zero && *len == zero))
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
    }
}

fn needs_page(pool: &Pool, body: &Adapter, view: bool) -> bool {
    (0..body.ops.len()).any(|pc| touches(pool, body, view, pc))
}

// Guard only when one arm contains all direct accesses. A branch can
// skip the call and leave its arm, but cannot jump into its middle.
// Internal callees have their own entries in the reachability analysis.
fn arm(pool: &Pool, body: &Adapter) -> Option<usize> {
    let mut sites = (0..body.ops.len()).filter(|&pc| touches(pool, body, false, pc));
    let first = sites.next()?;
    let last = sites.next_back().unwrap_or(first);
    let mut depth = 0usize;
    for op in &body.ops[..first] {
        match op {
            I::Block(_) | I::If(_) | I::Loop(_) => depth += 1,
            I::End => depth -= 1,
            _ => {}
        }
    }
    if depth == 0 {
        return None;
    }
    let mut nested = 0usize;
    for op in &body.ops[first..last] {
        match op {
            I::Block(_) | I::If(_) | I::Loop(_) => nested += 1,
            I::Else | I::End if nested == 0 => return None,
            I::End => nested -= 1,
            _ => {}
        }
    }
    Some(first)
}

// The private read helper sees boxed values only. Scalar operations and
// muxed addresses touch scratch only on a single, dominated branch. The
// optional map needs its buffers only if the event is actually emitted.
fn guard_site(pool: &Pool, helper: &Helper, body: &Adapter, events: bool) -> Option<usize> {
    // Inserting a call must never move a dynamic scratch relocation.
    if !body.dynamic.is_empty() {
        return None;
    }
    match helper {
        Helper::NumericRead => Some(0),
        Helper::Typed(Call {
            op: Op::Event(_),
            args,
            ..
        }) if events
            && args.iter().any(|ty| matches!(ty, Ty::Option(_)))
            && needs_page(pool, body, false) =>
        {
            Some(0)
        }
        Helper::Word(Ty::I128, _) | Helper::Pack(Ty::I128) if pool.shared_codec => arm(pool, body),
        Helper::Pack(t) if pool.writes.number(t) => arm(pool, body),
        Helper::Typed(Call {
            op: Op::Host(_),
            args,
            ..
        }) if (pool.shared_codec || pool.writes.muxed) && args == &[Ty::MuxedAddress] => {
            arm(pool, body)
        }
        _ => None,
    }
}

// Use one predicate in ordinary reachability, initializer retention and
// guard insertion. Even if every method can start on a zero-page VM, a
// boxed operand may still enter a branch that needs the first page.
pub(super) fn wide_guard(pool: &Pool, helper: &Helper, body: &Adapter) -> Option<usize> {
    if !pool.wide_reads && !pool.shared_codec {
        return None;
    }
    guard_site(pool, helper, body, pool.shared_codec)
}

pub(super) fn has_guard(pool: &Pool, layout: &Layout, adapters: &[Adapter]) -> bool {
    layout
        .helpers
        .iter()
        .zip(adapters)
        .any(|(helper, body)| wide_guard(pool, helper, body).is_some())
}

pub(super) fn guard(body: &mut Adapter, at: usize, init: u32) {
    let index = body.checks.partition_point(|(pc, _)| *pc < at);
    for (pc, _) in &mut body.checks[index..] {
        *pc += 2;
    }
    body.checks.insert(index, (at, init));
    // The view plan rejects dynamic offsets before it builds its helpers.
    body.ops.splice(at..at, [I::Call(init), I::Drop]);
}

pub(super) struct Dependencies<'a> {
    pub(super) name: &'a str,
    // Keep multiplicity for the upper bound on immutable vector pushes.
    pub(super) methods: Vec<&'a str>,
    helpers: Vec<(usize, usize)>,
    pub(super) direct_load: bool,
    pub(super) repeats: bool,
}

impl<'a> Dependencies<'a> {
    // Call graph reachability without any memory-specific assumptions.
    // A call in a conditional is enough to make the entry a candidate.
    pub(super) fn callers(roots: &[Self], ids: &[usize]) -> BTreeSet<&'a str> {
        let mut names = BTreeSet::new();
        loop {
            let count = names.len();
            for root in roots {
                if root.helpers.iter().any(|(id, _)| ids.contains(id))
                    || root.methods.iter().any(|m| names.contains(m))
                {
                    names.insert(root.name);
                }
            }
            if names.len() == count {
                return names;
            }
        }
    }

    pub(super) fn of(
        method: &'a Method,
        uses: &[usize],
        before: &[usize],
        direct_load: bool,
    ) -> Self {
        let helpers = uses
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                let count = n.saturating_sub(before.get(i).copied().unwrap_or(0));
                (count > 0).then_some((i, count))
            })
            .collect();
        let mut result = Self {
            name: &method.name,
            methods: Vec::new(),
            helpers,
            direct_load,
            repeats: false,
        };
        result.scan(&method.code);
        result
    }

    fn scan(&mut self, code: &'a [Step]) {
        for step in code {
            match step {
                Step::Invoke(name) => {
                    self.methods.push(name);
                }
                Step::Block(block) => self.scan(block),
                Step::Bounded(a, b, _) | Step::If(a, b) | Step::While(a, b) => {
                    self.repeats |= !matches!(step, Step::If(..));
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
        if !pool.numeric_reads {
            if let Helper::Vector(n @ 1..=3) = helper {
                short_vector(pool, body, *n);
                if *n == 2 && layout.key_globals {
                    key_cache::remember_short(body);
                }
                continue;
            }
        }
        if let Some(at) = guard_site(pool, helper, body, true) {
            guard(body, at, init);
            continue;
        }
        let view = matches!(helper, Helper::Buffer(Call {op: Op::Storage(..),ret: Ty::Option(t),..}) if layout.page_views.contains(t));
        required[i] = needs_page(pool, body, view);
    }
    let warm = reach(adapters, roots, required);
    layout.uses[init as usize] = warm.len();
    adapters[init as usize] = initialize(&pool.data);
    pool.data.clear();
    warm
}

pub(super) struct Selection<'a> {
    pub(super) warm: BTreeSet<&'a str>,
    // Only rewrite constructors reached from an actual page-free root.
    // Each arity has a single interned Vector adapter.
    vectors: u8,
}

impl Selection<'_> {
    fn arity(&self, helper: &Helper) -> Option<usize> {
        match helper {
            Helper::Vector(n @ 1..=MAX_VECTOR) if self.vectors & (1 << n) != 0 => Some(*n),
            _ => None,
        }
    }

    pub(super) fn apply(&self, pool: &mut Pool, layout: &mut Layout, adapters: &mut [Adapter]) {
        if self.vectors == 0 {
            return;
        }
        if self.warm.is_empty() {
            use_empty_vector(pool, layout, adapters, self);
        }
        for (helper, body) in layout.helpers.iter().zip(adapters) {
            let Some(n) = self.arity(helper) else {
                continue;
            };
            let remember = cached_pair(helper, body);
            if self.warm.is_empty() {
                // There is no bulk path to keep in a page-free module.
                body.ops.clear();
            } else if let Some(bulk) = layout.key_bulk.take_if(|_| remember) {
                // Once warm, a second single-entry cache cannot help.
                // A larger table may still hit across alternating keys.
                body.ops = bulk;
            }
            short_vector(pool, body, n);
            if remember {
                // Both branches see the same immutable pair.
                debug_assert!(layout.globals.is_empty());
                layout.globals.resize(3, 0);
                layout.key_globals = true;
                key_cache::remember_short(body);
            }
        }
    }
}

// Plain vector constructors only *store* their inputs. The pair cache
// installed by key_cache::reserve also reads its previous inputs.
fn cached_pair(helper: &Helper, body: &Adapter) -> bool {
    matches!(helper, Helper::Vector(2)) && body.ops.iter().any(|op| matches!(op, I::I64Load(_)))
}

// Reuse the import slot when every bulk call belongs to a short constructor
// that we are about to replace. An unrelated SDK call can still need the
// old two-argument ABI, including empty constructors redirected earlier.
fn use_empty_vector(pool: &mut Pool, layout: &Layout, adapters: &[Adapter], plan: &Selection<'_>) {
    let Some(slot) = pool
        .hosts
        .iter()
        .position(|name| *name == "vec_new_from_linear_memory")
    else {
        return;
    };
    if pool.hosts.contains(&"vec_new") {
        return;
    }
    for (helper, body) in layout.helpers.iter().zip(adapters) {
        if plan.arity(helper).is_some() {
            continue;
        }
        if body.ops.iter().enumerate().any(|(pc, op)| {
            matches!(op, I::Call(id) if *id as usize == slot)
                && body
                    .checks
                    .binary_search_by_key(&pc, |&(at, _)| at)
                    .is_err()
        }) {
            return;
        }
    }
    pool.hosts[slot] = "vec_new";
}

// Scalar and buffered entry points can share a module without record
// views. Defer the page only if a repeatable public call can skip it.
pub(super) fn select<'a>(
    program: &Program,
    pool: &Pool,
    layout: &Layout,
    adapters: &[Adapter],
    roots: &[Dependencies<'a>],
    total: usize,
    spaces: &[linear::Space],
) -> Option<Selection<'a>> {
    // A public prelude runs before page::emit. A private one is dominated
    // by its callers' initializers, via the normal direct-call graph.
    // Raw host memory operations can inspect unrelated scratch bytes.
    if spaces.len() != roots.len()
        || total > 65536
        || pool.data.len() > 1024
        || (pool.shared_codec && spaces.iter().any(|s| s.observes_handles))
        || layout.helpers.iter().any(|h| {
            matches!(
                h, Helper::Typed(Call { op: Op::Host(name) | Op::ExplicitHost(name), .. }) if name.contains("linear_memory")
            )
        })
        || roots.iter().any(|entry| {
            program.defs.functions[entry.name].public
                && entry
                    .helpers
                    .iter()
                    .any(|&(id, _)| matches!(layout.helpers[id], Helper::ArrayInput))
        })
    {
        return None;
    }
    // Keep the original dynamic offsets relative to the complete static
    // layout. Initialize one page before reserve_scratch computes how many
    // more to grow. No operations are inserted inside these adapters.
    let required: Vec<_> = adapters
        .iter()
        .enumerate()
        .map(|(id, body)| {
            // Only a boxed operand enters the guarded reader. A small
            // operand can still return a short vector without a page.
            if wide_guard(pool, &layout.helpers[id], body).is_some() {
                return false;
            }
            !body.dynamic.is_empty()
                || matches!(layout.helpers[id], Helper::ArrayInput | Helper::Window(_))
                || needs_page(pool, body, false)
        })
        .collect();
    let warm = reach(adapters, roots, required.clone());
    let callable = |name: &str| name != "__constructor" && program.defs.functions[name].public;
    let mut direct: Vec<_> = required.into_iter().map(Demand::from).collect();
    for (id, (helper, body)) in layout.helpers.iter().zip(adapters).enumerate() {
        if let Helper::Vector(n @ 1..=MAX_VECTOR) = helper {
            // Do not shift a relocation or overwrite another private bank.
            if body.dynamic.is_empty()
                && body.checks.is_empty()
                && (layout.globals.is_empty() || !cached_pair(helper, body))
            {
                direct[id] = Demand::vector(*n);
            }
        }
    }
    if direct.iter().any(|d| d.vectors != 0) {
        let costs = demands(adapters, roots, &direct, |i| spaces[i].observes_handles);
        let proposed = warm_methods(&costs);
        let saved = warm
            .difference(&proposed)
            .filter(|name| callable(name))
            .count();
        let public = roots.iter().filter(|r| callable(r.name)).count();
        // An added import charges every invocation. Require a majority
        // for small modules. For a mixed surface require four entries
        // and one third of the entries, or six entries and one quarter.
        if saved > 0
            && (proposed.is_empty()
                || pool.hosts.contains(&"vec_push_back")
                || 2 * saved > public
                || (saved >= 6 && 4 * saved >= public)
                || (saved >= 4 && 3 * saved >= public))
        {
            let vectors = costs
                .iter()
                .filter(|(name, _)| program.defs.functions[**name].public)
                .fold(0, |mask, (_, d)| mask | d.vectors);
            return Some(Selection {
                warm: proposed,
                vectors,
            });
        }
    }
    (warm.is_empty()
        || roots
            .iter()
            .any(|r| callable(r.name) && !warm.contains(r.name)))
    .then_some(Selection { warm, vectors: 0 })
}

// Building immutable vectors of sizes six and two writes 21+3 words.
// Several pairs can fit that same budget. Independently bound the total
// host pushes, including through aliases and both arms of every branch.
const MAX_VECTOR: usize = 6;
const MAX_PUSHES: usize = 14;
const MAX_COPIES: usize = 24;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Demand {
    pushes: usize,
    copies: usize,
    vectors: u8,
}

impl From<bool> for Demand {
    fn from(page: bool) -> Self {
        if page {
            Self::PAGE
        } else {
            Self::default()
        }
    }
}

impl Demand {
    fn vector(n: usize) -> Self {
        debug_assert!((1..=MAX_VECTOR).contains(&n));
        Self {
            pushes: n,
            copies: n * (n + 1) / 2,
            vectors: 1 << n,
        }
    }

    const PAGE: Self = Self {
        pushes: MAX_PUSHES + 1,
        copies: MAX_COPIES + 1,
        vectors: 0,
    };

    fn add(&mut self, other: Self, count: usize) {
        self.pushes = self
            .pushes
            .saturating_add(other.pushes.saturating_mul(count));
        self.copies = self
            .copies
            .saturating_add(other.copies.saturating_mul(count));
        self.vectors |= other.vectors;
        if self.pushes > MAX_PUSHES || self.copies > MAX_COPIES {
            *self = Self::PAGE;
        }
    }

    fn pin(&mut self, protected: bool) {
        if protected && self.pushes != 0 {
            *self = Self::PAGE;
        }
    }
}

fn warm_methods<'a>(costs: &BTreeMap<&'a str, Demand>) -> BTreeSet<&'a str> {
    costs
        .iter()
        .filter_map(|(&name, &cost)| (cost == Demand::PAGE).then_some(name))
        .collect()
}

pub(super) fn reach<'a>(
    adapters: &[Adapter],
    roots: &[Dependencies<'a>],
    required: Vec<bool>,
) -> BTreeSet<&'a str> {
    let direct: Vec<_> = required.into_iter().map(Demand::from).collect();
    warm_methods(&demands(adapters, roots, &direct, |_| false))
}

// Include both arms of a branch and every occurrence of a callee.
// Recompute each cost from its own direct uses on each pass. Cycles
// carrying a positive cost saturate at PAGE. A cold call can therefore
// never reach a bulk-only callee without first running the initializer.
fn demands<'a>(
    adapters: &[Adapter],
    roots: &[Dependencies<'a>],
    direct: &[Demand],
    protected: impl Fn(usize) -> bool,
) -> BTreeMap<&'a str, Demand> {
    let mut helpers = direct.to_vec();
    loop {
        let mut changed = false;
        for (i, body) in adapters.iter().enumerate() {
            let mut next = direct[i];
            for &(_, id) in &body.checks {
                next.add(helpers[id as usize], 1);
            }
            if next.vectors != 0 {
                next.pin(body.ops.iter().any(|op| matches!(op, I::Loop(_))));
            }
            if helpers[i] != next {
                helpers[i] = next;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut costs: BTreeMap<_, _> = roots.iter().map(|r| (r.name, Demand::default())).collect();
    loop {
        let mut changed = false;
        for (i, root) in roots.iter().enumerate() {
            let mut next = Demand::from(root.direct_load);
            for &(id, count) in &root.helpers {
                next.add(helpers[id], count);
            }
            for name in &root.methods {
                if let Some(&callee) = costs.get(name) {
                    next.add(callee, 1);
                }
            }
            next.pin(root.repeats || protected(i));
            if costs[root.name] != next {
                costs.insert(root.name, next);
                changed = true;
            }
        }
        if !changed {
            return costs;
        }
    }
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

#[cfg(test)]
#[path = "../../../tests/internal/shared_page.rs"]
mod shared_tests;
