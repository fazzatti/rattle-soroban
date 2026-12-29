//! Entry-point costs are separate even when the emitted helper is shared.
use super::*;
use wasmi::{Caller, Engine, Linker, Module, Store};

#[derive(Default)]
struct Trace {
    values: Vec<Vec<i64>>,
    bulk: Vec<usize>,
    pushes: usize,
}

impl Trace {
    fn put(&mut self, values: Vec<i64>) -> i64 {
        let handle = (self.values.len() as i64) << 33 | 75;
        self.values.push(values);
        handle
    }

    fn get(&self, handle: i64) -> &[i64] {
        assert_eq!(handle as u32, 75);
        &self.values[(handle as u64 >> 33) as usize]
    }
}

fn vectors(engine: &Engine) -> Linker<Trace> {
    let mut linker = Linker::<Trace>::new(engine);
    let (_, module, field, ..) = *host::get("vec_new").unwrap();
    linker
        .func_wrap(module, field, |mut c: Caller<'_, Trace>| {
            c.data_mut().put(vec![])
        })
        .unwrap();
    let (_, module, field, ..) = *host::get("vec_new_from_linear_memory").unwrap();
    linker
        .func_wrap(
            module,
            field,
            |mut c: Caller<'_, Trace>, pos: i64, len: i64| {
                assert_eq!((pos as u32, len as u32), (4, 4));
                let at = (pos as u64 >> 32) as usize;
                let n = (len as u64 >> 32) as usize;
                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                let items = memory.data(&c)[at..at + n * 8]
                    .chunks_exact(8)
                    .map(|b| i64::from_le_bytes(b.try_into().unwrap()))
                    .collect();
                c.data_mut().bulk.push(n);
                c.data_mut().put(items)
            },
        )
        .unwrap();
    let (_, module, field, ..) = *host::get("vec_push_back").unwrap();
    linker
        .func_wrap(
            module,
            field,
            |mut c: Caller<'_, Trace>, handle: i64, item: i64| {
                let mut values = c.data().get(handle).to_vec();
                values.push(item);
                c.data_mut().pushes += 1;
                c.data_mut().put(values)
            },
        )
        .unwrap();
    linker
}

#[test]
fn unrelated_observers_and_loops_keep_bulk_calls_only_on_their_own_paths() {
    let mut p = crate::soroban::build(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::Val;
        fn pair(n:u32)->(u32,u32) { (n,17) }
        #[contract] pub fn small(n:u32)->(u32,u32) { pair(n) }
        #[contract] pub fn four(n:u32)->(u32,u32,u32,u32) { (n,2,3,4) }
        #[contract] pub fn five(n:u32)->(u32,u32,u32,u32,u32) { (n,2,3,4,5) }
        #[contract] pub fn six(n:u32)->(u32,u32,u32,u32,u32,u32) { (n,2,3,4,5,6) }
        #[contract] pub fn observe(a:Val,b:Val)->(bool,bool) {
            (a.shallow_eq(&b), b.shallow_eq(&a))
        }
        #[contract] pub fn repeated(n:u32)->(u32,u32) {
            let mut out=pair(n);
            let mut i=0u32;
            #[bounded(4)] while i<n { out=pair(i); i+=1; }
            out
        }
    ",
    )
    .unwrap();
    let original: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    let (cpu, _) = encode(&p).unwrap();
    assert_eq!(pages(&cpu), 1);
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, _) = encode(&p).unwrap();
    assert_eq!(pages(&wasm), 0);
    lift::decode(&mut p, &wasm).unwrap();
    for (m, expected) in p.methods.iter().zip(original) {
        assert_eq!(m.code, expected);
    }
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let linker = vectors(&engine);
    for (name, expected) in [
        ("small", &[2, 17][..]),
        ("four", &[2, 2, 3, 4][..]),
        ("five", &[2, 2, 3, 4, 5][..]),
        ("six", &[2, 2, 3, 4, 5, 6][..]),
        ("repeated", &[1, 17][..]),
        ("observe", &[0, 0][..]),
    ] {
        let mut store = Store::new(&engine, Trace::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let result = if name == "observe" {
            instance
                .get_typed_func::<(i64, i64), i64>(&store, name)
                .unwrap()
                .call(&mut store, (u32val(2), u32val(3)))
                .unwrap()
        } else {
            instance
                .get_typed_func::<i64, i64>(&store, name)
                .unwrap()
                .call(&mut store, u32val(2))
                .unwrap()
        };
        let items: Vec<_> = expected
            .iter()
            .map(|&n| {
                if name == "observe" {
                    n as i64
                } else {
                    u32val(n)
                }
            })
            .collect();
        assert_eq!(store.data().get(result), items, "{name}");
        let memory = instance.get_memory(&store, "memory").unwrap();
        let hot = matches!(name, "observe" | "repeated");
        assert_eq!(
            memory.data(&store).len(),
            if hot { 65536 } else { 0 },
            "{name}"
        );
        assert_eq!(store.data().pushes, if hot { 0 } else { items.len() });
        assert!(!store.data().bulk.is_empty());
        assert!(store
            .data()
            .bulk
            .iter()
            .all(|n| *n == if hot { 2 } else { 0 }));
    }
}

#[test]
fn repeated_calls_through_both_graphs_saturate_and_pin_callers() {
    let mut p = token();
    let mut leaf = p.methods.pop().unwrap();
    leaf.name = "leaf".into();
    leaf.code.clear();
    let mut parent = leaf.clone();
    parent.name = "parent".into();
    parent.code = vec![Step::Invoke("leaf".into()); 2];
    let mut root = leaf.clone();
    root.name = "root".into();
    root.code = vec![Step::Invoke("parent".into()); 2];
    let mut bodies = [
        Adapter::default(),
        Adapter {
            checks: vec![(0, 0), (1, 0)],
            ops: vec![I::Call(0), I::Call(0)],
            ..Adapter::default()
        },
    ];
    let pair = Demand::vector(2);
    let costs = |outer: &Method, middle: &Method, inner: &Method, count, adapters: &[Adapter]| {
        let roots = [
            Dependencies::of(outer, &[], &[], false),
            Dependencies::of(middle, &[], &[], false),
            Dependencies::of(inner, &[0, count], &[], false),
        ];
        let costs = demands(adapters, &roots, &[pair, Demand::default()], |_| false);
        ["leaf", "parent", "root"].map(|k| costs[k].pushes)
    };
    let hot = Demand::PAGE.pushes;
    assert_eq!(costs(&root, &parent, &leaf, 1, &bodies), [4, 8, hot]);
    assert_eq!(costs(&root, &parent, &leaf, 2, &bodies), [8, hot, hot]);
    assert_eq!(costs(&root, &parent, &leaf, usize::MAX, &bodies), [hot; 3]);
    leaf.code.push(Step::Invoke("root".into()));
    assert_eq!(costs(&root, &parent, &leaf, 1, &bodies), [hot; 3]);
    leaf.code.clear();
    bodies[1].ops.push(I::Loop(Block::Empty));
    assert_eq!(costs(&root, &parent, &leaf, 1, &bodies), [hot; 3]);
}

#[test]
fn account_for_cumulative_copy_work_and_short_pushes_independently() {
    let mut cost = Demand::vector(6);
    cost.add(Demand::vector(2), 1);
    assert_eq!((cost.pushes, cost.copies), (8, 24));
    cost.add(Demand::vector(1), 1);
    assert!(cost == Demand::PAGE);
    let mut pairs = Demand::vector(3);
    pairs.add(Demand::vector(2), 5);
    assert_eq!((pairs.pushes, pairs.copies), (13, 21));
    pairs.add(Demand::vector(1), 1);
    assert_eq!((pairs.pushes, pairs.copies), (14, 22));
    pairs.add(Demand::vector(1), 1);
    assert!(pairs == Demand::PAGE);
    let mut bulk = Demand::default();
    bulk.add(Demand::vector(2), usize::MAX);
    assert!(bulk == Demand::PAGE);
}

#[test]
fn a_pair_cache_requires_disjoint_globals_and_unchanged_relocations() {
    let p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn pair(x:u32)->(u32,u32){(x,7)}",
    )
    .unwrap();
    let roots = [Dependencies::of(&p.methods[0], &[1], &[], false)];
    let spaces = [linear::Space::default()];
    let mut pool = Pool {
        hosts: vec!["vec_new_from_linear_memory"],
        ..Pool::default()
    };
    let mut layout = Layout::default();
    layout.intern(Helper::Vector(2));
    let mut bodies = [Adapter {
        ops: vec![I::I64Load(w::MemArg {
            offset: 0,
            align: 3,
            memory_index: 0,
        })],
        ..Adapter::default()
    }];
    let choose = |l: &Layout, a: &[Adapter]| select(&p, &pool, l, a, &roots, 24, &spaces);
    assert!(select(&p, &pool, &layout, &bodies, &roots, 24, &[]).is_none());
    layout.globals.push(41);
    assert!(choose(&layout, &bodies).is_none());
    layout.globals.clear();
    bodies[0].dynamic.push(0);
    assert!(choose(&layout, &bodies).is_none());
    bodies[0].dynamic.clear();
    bodies[0].checks.push((1, 0));
    assert!(choose(&layout, &bodies).is_none());
    bodies[0].checks.clear();
    let plan = choose(&layout, &bodies).unwrap();
    plan.apply(&mut pool, &mut layout, &mut bodies);
    assert!(layout.key_globals);
    assert_eq!(layout.globals, [0; 3]);
    assert!(bodies[0].ops.iter().any(|i| matches!(i, I::GlobalSet(2))));
    assert!(!needs_page(&pool, &bodies[0], false));
}

#[test]
fn a_larger_module_can_amortize_an_import_across_a_third_of_its_exports() {
    let mut src = String::from("#![dialect(Rust)]\n#![soroban]\n");
    for i in 0..4 {
        src.push_str(&format!(
            "#[contract] pub fn pair{i}(x:u32)->(u32,u32){{(x,{i})}}\n"
        ));
    }
    src.push_str(
        "#[contract] pub fn bulk(x:u32)->(u32,u32,u32,u32,u32,u32,u32){(x,2,3,4,5,6,7)}\n",
    );
    for i in 0..8 {
        src.push_str(&format!("#[contract] pub fn scalar{i}(x:u32)->u32{{x}}\n"));
        if i >= 6 {
            let mut p = crate::soroban::build(&src).unwrap();
            p.defs.optimization = OptimizationGoal::Memory;
            let (wasm, layout) = encode(&p).unwrap();
            assert_eq!(layout.imports, if i == 6 { 2 } else { 1 });
            lift::decode(&mut p, &wasm).unwrap();
        }
    }
}
