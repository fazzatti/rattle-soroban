use super::*;
use adapters::u32val;
use wasmi::{Caller, Engine, Instance, Linker, Module, Store};

const SLICES: &str = include_str!("../parity/slices/contract.rt");
const SORT: &str = include_str!("../parity/assembly/contract.rt");

fn build(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p.defs.optimization = crate::OptimizationGoal::Memory;
    p
}

type Trace = Vec<Vec<i64>>;

fn runtime(src: &str) -> (Store<Trace>, Instance) {
    let mut p = build(src);
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, if src == SLICES { 2 } else { 1 });
    lift::decode(&mut p, &wasm).unwrap();
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("v", "g", |mut c: Caller<'_, Trace>, ptr: i64, len: i64| {
            assert_eq!((ptr as u32, len as u32), (4, 4));
            let m = c.get_export("memory").unwrap().into_memory().unwrap();
            let start = (ptr as u64 >> 32) as usize;
            let size = (len as u64 >> 32) as usize;
            let values = m.data(&c)[start..start + 8 * size]
                .chunks_exact(8)
                .map(|p| i64::from_le_bytes(p.try_into().unwrap()))
                .collect();
            let id = c.data().len();
            c.data_mut().push(values);
            (id as i64) << 32 | 75
        })
        .unwrap();
    linker
        .func_wrap("b", "3", |_: i64, _: i64| -> i64 {
            panic!("unexpected byte materialization")
        })
        .unwrap();
    let mut store = Store::new(&engine, Vec::new());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    (store, instance)
}

#[test]
fn two_independent_bulk_copies_precede_the_public_pair_in_source_order() {
    let (mut store, vm) = runtime(SLICES);
    let exchange = vm.get_typed_func::<i64, i64>(&store, "exchange").unwrap();
    for at in 0..=2 {
        store.data_mut().clear();
        let mut left = [1, 2, 3, 4];
        let mut right = [6, 7];
        left[at..at + 2].swap_with_slice(&mut right);
        let handle = exchange.call(&mut store, u32val(at)).unwrap();
        assert_eq!(handle, 2i64 << 32 | 75);
        assert_eq!(
            store.data(),
            &[
                left.map(u32val).to_vec(),
                right.map(u32val).to_vec(),
                vec![75, 1i64 << 32 | 75]
            ]
        );
    }
    for at in [3, 4, u32::MAX as usize] {
        store.data_mut().clear();
        assert!(exchange.call(&mut store, u32val(at)).is_err());
        assert!(store.data().is_empty());
    }
}

#[test]
fn rotate_and_replace_leave_all_intermediate_views_private() {
    let (mut store, vm) = runtime(SLICES);
    let rotate = vm
        .get_typed_func::<(i64, i64), i64>(&store, "rotate")
        .unwrap();
    let replace = vm.get_typed_func::<i64, i64>(&store, "replace").unwrap();
    for at in 0..=4 {
        for right in [false, true] {
            let mut expected = [2, 3, 5, 7];
            if right {
                expected.rotate_right(at)
            } else {
                expected.rotate_left(at)
            }
            store.data_mut().clear();
            assert_eq!(
                rotate.call(&mut store, (u32val(at), right.into())).unwrap(),
                75
            );
            assert_eq!(store.data(), &[expected.map(u32val)]);
        }
    }
    store.data_mut().clear();
    assert!(rotate.call(&mut store, (u32val(5), 1)).is_err());
    assert!(replace.call(&mut store, u32val(3)).is_err());
    assert!(store.data().is_empty());
    assert_eq!(replace.call(&mut store, u32val(2)).unwrap(), 75);
    assert_eq!(store.data(), &[[6, 6, 7].map(u32val)]);
}

#[test]
fn both_vector_sources_need_direct_reads_and_exact_return_types() {
    let p = build(SLICES);
    let sig = &p.defs.functions["exchange"];
    let method = p.methods.iter().find(|m| m.name == "exchange").unwrap();
    assert!(pair(method, sig).is_some());
    let last = method.code.len() - 1;
    for at in [last, last - 1] {
        let mut m = method.clone();
        m.code[at] = Step::Drop;
        assert!(pair(&m, sig).is_none());
    }
    let mut bad = method.clone();
    let left=bad.code[..last-1].iter().rposition(|s| matches!(s,Step::Call(c) if c.op==Op::Representation && matches!(c.ret, Ty::Vec(_)))).unwrap();
    bad.code[left] = Step::Drop;
    assert!(pair(&bad, sig).is_none());
    let convert = Call {
        op: Op::Representation,
        args: vec![Ty::Array(Box::new(Ty::U32), 3)],
        ret: Ty::Vec(Box::new(Ty::U32)),
    };
    let read = Step::Call(convert.clone());
    assert!(internal_views(
        &[Step::Block(vec![read.clone(), Step::Get(1)])],
        &convert
    ));
    assert!(!internal_views(&[Step::If(vec![], vec![read])], &convert));
}

#[test]
fn bounded_repetition_and_cached_keys_need_only_the_return_constructor() {
    let (mut store, vm) = runtime(SORT);
    let copies = vm
        .get_typed_func::<(i64, i64), i64>(&store, "copies")
        .unwrap();
    let cached = vm
        .get_typed_func::<(i64, i64, i64), i64>(&store, "cached")
        .unwrap();
    for n in [0, 1, 2, 3, 4, 5, 6, 29, u32::MAX as usize] {
        let times = n % 5 + 1;
        store.data_mut().clear();
        assert_eq!(
            copies.call(&mut store, (u32val(23), u32val(n))).unwrap(),
            75
        );
        assert_eq!(
            store.data(),
            &[[23, if times == 1 { 0 } else { 23 }, 2 * times].map(u32val)]
        );
    }
    for [a, b, c] in [
        [3, 2, 1],
        [4, 0, 1],
        [17, 2, 7],
        [10, 6, 5],
        [u32::MAX as usize, 1, 0],
    ] {
        store.data_mut().clear();
        let mut keys = [a, b, c];
        keys.sort_by_cached_key(|x| *x % 5);
        assert_eq!(
            cached
                .call(&mut store, (u32val(a), u32val(b), u32val(c)))
                .unwrap(),
            75
        );
        assert_eq!(store.data(), &[[keys[0], keys[1], keys[2], 3].map(u32val)]);
    }
}
