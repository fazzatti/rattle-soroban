use super::*;
use crate::OptimizationGoal;
use wasmparser::{Parser, Payload};

fn token() -> Program {
    let mut p = crate::soroban::build(include_str!("../../../examples/sep41/token.rt")).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn pages(wasm: &[u8]) -> u64 {
    Parser::new(0)
        .parse_all(wasm)
        .find_map(|p| match p.unwrap() {
            Payload::MemorySection(memories) => {
                Some(memories.into_iter().next().unwrap().unwrap().initial)
            }
            _ => None,
        })
        .unwrap()
}

#[test]
fn getter_paths_skip_initialization_and_writers_initialize_once() {
    let mut p = token();
    let original: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    let (ordinary, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, 15);
    assert_eq!(pages(&ordinary), 1);
    assert_eq!(layout.event_maps.len(), 1);
    assert!(
        matches!(&layout.helpers[*layout.event_maps.first().unwrap()],Helper::Typed(Call{
        op:Op::Pack(keys), ret:Ty::Named(name), ..
    }) if name=="AllowanceData" && keys==&["amount","live_until_ledger"])
    );
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(pages(&wasm), 0);
    assert_eq!(layout.imports, 17);
    assert_eq!(
        layout.page_views,
        BTreeSet::from([Ty::Named("Metadata".into())])
    );
    let pages: Vec<_> = p
        .methods
        .iter()
        .zip(&layout.sites)
        .filter_map(|(m, sites)| {
            let count = sites
                .iter()
                .filter(|site| matches!(site.action, Action::Initialize(_)))
                .count();
            assert!(count <= 1);
            (count == 1).then_some(m.name.as_str())
        })
        .collect();
    assert_eq!(
        pages,
        [
            "__constructor",
            "allowance",
            "approve",
            "transfer",
            "transfer_from",
            "burn",
            "burn_from"
        ]
    );
    assert!(lift::decode(&mut p, &ordinary)
        .unwrap_err()
        .contains("canonical"));
    lift::decode(&mut p, &wasm).unwrap();
    for (m, source) in p.methods.iter().zip(original) {
        assert_eq!(m.code, source, "{}", m.name);
    }
    p.defs.optimization = OptimizationGoal::Cpu;
    assert!(lift::decode(&mut p, &wasm).is_err());
}

#[test]
fn ineligible_buffer_consumers_and_dynamic_offsets_are_conservative() {
    let p = token();
    let mut spaces = linear::Space::plans(&p);
    linear::Space::prepare_writebacks(&p, &mut spaces);
    linear::Space::plan_records(&p, &mut spaces);
    let mut l = Layout::default();
    for (m, s) in p.methods.iter().zip(&spaces) {
        l.collect(&m.code, s);
    }
    let eligible = plan(&p.defs, &l, &[], 1024);
    assert_eq!(eligible.len(), 1);
    assert!(plan(&p.defs, &l, &[], 1025).is_empty());
    assert!(plan(
        &p.defs,
        &l,
        &[Adapter {
            dynamic: vec![1],
            ..Adapter::default()
        }],
        0
    )
    .is_empty());
    for h in [
        Helper::ArrayInput,
        Helper::Buffer(Call {
            op: Op::FreshBytes,
            args: vec![Ty::Bytes],
            ret: Ty::Bytes,
        }),
        Helper::Typed(Call {
            op: Op::Host("bytes_copy_to_linear_memory".into()),
            args: vec![],
            ret: Ty::Void,
        }),
        Helper::Typed(Call {
            op: Op::Check,
            args: vec![Ty::Array(Box::new(Ty::U32), 2)],
            ret: Ty::Void,
        }),
    ] {
        l.helpers.push(h);
        assert!(plan(&p.defs, &l, &[], 0).is_empty());
        l.helpers.pop();
    }
    l.helpers
        .retain(|h| !matches!(h,Helper::Buffer(Call{op:Op::Field(key),..}) if key=="symbol"));
    assert!(plan(&p.defs, &l, &[], 0).is_empty());
}

#[test]
fn initializer_is_resolved_to_its_own_retained_body_after_relocation() {
    let mut layout = Layout::default();
    let init = layout.intern(Helper::Page);
    let other = layout.intern(Helper::Pack(Ty::I128));
    layout.imports = 2;
    layout.retained = vec![other as usize, init as usize];
    assert_eq!(target(&layout, None).unwrap(), None);
    assert!(target(&layout, Some(init)).is_err());
    for bad in [
        Binding::Identity,
        Binding::Call(0),
        Binding::Call(2),
        Binding::Call(4),
    ] {
        layout.bindings = vec![bad];
        assert!(target(&layout, Some(init)).is_err());
    }
    layout.bindings = vec![Binding::Call(3)];
    assert_eq!(target(&layout, Some(init)).unwrap(), Some(3));
}

#[test]
fn nested_calls_cycles_and_aliased_helpers_warm_only_one_component() {
    let mut p = token();
    let mut layout = Layout::default();
    let page = layout.intern(Helper::Page);
    layout.intern(Helper::Word(Ty::I128, 0));
    layout.intern(Helper::Pack(Ty::I128));
    let mut adapters = vec![
        Adapter::default(),
        Adapter {
            ops: vec![I::Call(2)],
            checks: vec![(0, 2)],
            ..Adapter::default()
        },
        Adapter {
            ops: vec![I::I64Load(w::MemArg {
                offset: 0,
                align: 0,
                memory_index: 0,
            })],
            ..Adapter::default()
        },
    ];
    let mut pool = Pool {
        data: vec![0; 16],
        ..Pool::default()
    };
    let mut m = p.methods.pop().unwrap();
    m.name = "x".into();
    m.code = vec![Step::Block(vec![Step::While(
        vec![],
        vec![Step::Invoke("y".into())],
    )])];
    let mut n = m.clone();
    n.name = "y".into();
    n.code = vec![Step::Invoke("x".into())];
    let roots = [
        Dependencies::of(&m, &[1, 2], &[1, 2]),
        Dependencies::of(&n, &[1, 3], &[1, 2]),
    ];
    assert_eq!(
        install(&mut pool, &mut layout, &mut adapters, page, &roots),
        BTreeSet::from(["x", "y"])
    );
    assert!(pool.data.is_empty());
    for _ in 0..2 {
        assert!(matches!(host(&mut pool, "vec_push_back"), I::Call(0)));
    }
}
