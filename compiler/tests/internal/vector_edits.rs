use super::*;
use crate::OptimizationGoal;
use wasmi::{Engine, Linker, Module, Store};

const SOURCE: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Vec,Val};
#[contract] pub struct Roles;
#[contractimpl] impl Roles {
    pub fn replace(items:Vec<u32>, i:u32, x:u32)->Vec<u32>{
        let mut v=items; v.set(i,x); v
    }
    pub fn append(items:Vec<u32>, x:u32)->Vec<u32>{
        let mut v=items; v.push_back(x); v
    }
    pub fn erase(items:Vec<u32>, i:u32)->Vec<u32>{
        let mut v=items; v.remove_unchecked(i); v
    }
    pub fn size(v:Vec<u32>)->u32{v.len()}
    pub fn empty(v:Vec<u32>)->bool{v.is_empty()}
    pub fn echo(x:u32)->u32{x}
    pub fn both(a:bool,b:bool)->bool{a && b}
    pub fn same(a:u32,b:u32)->bool{a == b}
}";

fn guest(src: &str, goal: OptimizationGoal) -> Vec<u8> {
    let mut program = crate::soroban::build(src).unwrap();
    frontend::constants::simplify(&mut program);
    forward_rows(&mut program);
    program.defs.optimization = goal;
    let before = program.methods.clone();
    let (wasm, _) = encode(&program).unwrap();
    lift::decode(&mut program, &wasm).unwrap();
    for (a, b) in program.methods.iter().zip(before) {
        assert_eq!(a.code, b.code, "{}", a.name);
    }
    wasm
}

fn imports(module: &Module) -> BTreeSet<&'static str> {
    module
        .imports()
        .map(|import| {
            host::IMPORTS
                .iter()
                .find(|h| (h.1, h.2) == (import.module(), import.name()))
                .unwrap()
                .0
        })
        .collect()
}

#[test]
fn actual_role_edits_and_short_vector_constructors_share_one_import() {
    let source = include_str!("../../../examples/rwa/rwa.rt");
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let wasm = guest(source, goal);
        let module = Module::new(&Engine::default(), &wasm[..]).unwrap();
        let names = imports(&module);
        for name in ["vec_del", "vec_insert", "vec_len"] {
            assert!(names.contains(name), "{names:?}");
        }
        assert!(!names.contains("vec_push_back"));
        assert!(!names.contains("vec_put"));
    }
}

#[test]
fn replace_checks_the_original_index_and_append_uses_the_actual_end() {
    let wasm = guest(SOURCE, OptimizationGoal::Memory);
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    assert_eq!(
        imports(&module),
        BTreeSet::from(["vec_del", "vec_insert", "vec_len"])
    );
    let mut linker = Linker::<Vec<Vec<i64>>>::new(&engine);
    for op in ["vec_del", "vec_insert", "vec_len"] {
        let (_, ns, name, ..) = *host::get(op).unwrap();
        let ty = module
            .imports()
            .find(|i| (i.module(), i.name()) == (ns, name))
            .unwrap();
        linker
            .func_new(
                ns,
                name,
                ty.ty().func().unwrap().clone(),
                move |mut c, args, out| {
                    let arg = |i: usize| args[i].i64().unwrap();
                    let mut values = c.data()[(arg(0) as u64 >> 33) as usize].clone();
                    let result = if op == "vec_len" {
                        u32val(values.len())
                    } else {
                        assert_eq!(arg(1) as u32, 4);
                        let index = (arg(1) as u64 >> 32) as usize;
                        if op == "vec_del" {
                            if index >= values.len() {
                                return Err(wasmi::Error::new("Object/IndexBounds"));
                            }
                            values.remove(index);
                        } else {
                            values.insert(index, arg(2));
                        }
                        let handle = ((c.data().len() as i64) << 33) | 75;
                        c.data_mut().push(values);
                        handle
                    };
                    out[0] = wasmi::Val::I64(result);
                    Ok(())
                },
            )
            .unwrap();
    }
    let original = vec![u32val(1), u32val(2), u32val(3)];
    let mut store = Store::new(&engine, vec![original.clone(), vec![]]);
    let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
    let replace = vm
        .get_typed_func::<(i64, i64, i64), i64>(&store, "replace")
        .unwrap();
    let append = vm
        .get_typed_func::<(i64, i64), i64>(&store, "append")
        .unwrap();
    let empty = (1i64 << 33) | 75;
    for i in 0..3 {
        let mut expected = original.clone();
        expected[i] = u32val(9);
        let handle = replace
            .call(&mut store, (75, u32val(i), u32val(9)))
            .unwrap();
        assert_eq!(store.data()[(handle >> 33) as usize], expected);
    }
    for (v, i) in [(75, 3), (75, u32::MAX as usize), (empty, 0)] {
        let before = store.data().len();
        let failure = replace
            .call(&mut store, (v, u32val(i), u32val(1)))
            .unwrap_err();
        assert!(failure.to_string().contains("Object/IndexBounds"));
        assert_eq!(store.data().len(), before);
    }
    for v in [75, empty] {
        let mut expected = store.data()[(v >> 33) as usize].clone();
        expected.push(u32val(8));
        let handle = append.call(&mut store, (v, u32val(8))).unwrap();
        assert_eq!(store.data()[(handle >> 33) as usize], expected);
    }
    assert_eq!(store.data()[0], original);
}

#[test]
fn observers_raw_calls_existing_insertions_and_frequent_edits_keep_both_imports() {
    for src in [
        SOURCE.replace(
            "pub fn echo(x:u32)->u32{x}",
            "pub fn raw(v:Val)->u64{v.get_payload()}",
        ),
        SOURCE.replace("v.push_back(x); v", "host::vec_push_back(v,x)"),
        SOURCE.replace("v.set(i,x); v", "v.set(i,x); v.insert(i,x); v"),
        SOURCE.replace(
            "pub fn echo(x:u32)->u32{x}",
            "pub fn again(v:Vec<u32>,x:u32)->Vec<u32>{Self::append(v,x)}",
        ),
    ] {
        let wasm = guest(&src, OptimizationGoal::Memory);
        let names = imports(&Module::new(&Engine::default(), &wasm[..]).unwrap());
        assert!(
            names.contains("vec_put") && names.contains("vec_push_back"),
            "{src}"
        );
    }
}

#[test]
fn dynamic_edits_reject_repeated_and_recursive_callers() {
    let p = crate::soroban::build(SOURCE).unwrap();
    let mut roots = p
        .methods
        .iter()
        .map(|m| page::Dependencies::of(m, &[usize::from(m.name == "append")], &[], false))
        .collect::<Vec<_>>();
    let append = roots.iter().position(|r| r.name == "append").unwrap();
    let echo = roots.iter().position(|r| r.name == "echo").unwrap();
    roots[echo].methods.push("append");
    assert!(cold(&p, &roots, &[0]));
    for i in [append, echo] {
        roots[i].repeats = true;
        assert!(!cold(&p, &roots, &[0]));
        roots[i].repeats = false;
    }
    roots[append].methods.push("echo");
    assert!(!cold(&p, &roots, &[0]));
    roots[append].methods.clear();
    roots[echo].methods.push("append");
    assert!(!cold(&p, &roots, &[0]));
}

#[test]
fn cold_vec_new_arm_requires_a_fresh_empty_vector_and_one_to_six_pushes() {
    let hosts = ["vec_new", "vec_push_back", "vec_new_from_linear_memory"];
    for n in [0, 1, 6, 7] {
        let mut ops = vec![I::Else, I::Call(0)];
        for i in 0..n {
            ops.extend([G(i as u32), I::Call(1)]);
        }
        ops.push(I::End);
        assert_eq!(fixed(&hosts, &ops, 2, n, 1), matches!(n, 1 | 6));

        // A bulk constructor without explicit zero offset and length
        // does not establish that the first insertion index is zero.
        ops[1] = I::Call(2);
        assert!(!fixed(&hosts, &ops, 2, n, 1));
    }
}

#[test]
fn fixed_indices_preserve_internal_calls_and_invalid_templates_cancel_every_edit() {
    let p = crate::soroban::build(SOURCE).unwrap();
    let spaces = linear::Space::plans(&p);
    let roots = p
        .methods
        .iter()
        .map(|m| page::Dependencies::of(m, &[0, usize::from(m.name == "replace")], &[], false))
        .collect::<Vec<_>>();
    let mut layout = Layout::default();
    layout.intern(Helper::Vector(2));
    let ty = Ty::Vec(Box::new(Ty::U32));
    layout.intern(Helper::Typed(Call {
        op: Op::Host("vec_put".into()),
        args: vec![ty.clone(), Ty::U32, Ty::U32],
        ret: ty,
    }));
    layout.direct.insert(1);
    layout.intern(Helper::Vector(1));
    let run = |change: fn(&mut [Adapter])| {
        let mut pool = Pool {
            hosts: vec![
                "vec_push_back",
                "vec_put",
                "vec_del",
                "vec_len",
                "vec_new_from_linear_memory",
            ],
            ..Pool::default()
        };
        let mut bodies = [
            Adapter {
                ops: vec![
                    I::MemorySize(0),
                    I::If(Block::Result(I64)),
                    K(4),
                    K(u32val(2)),
                    I::Call(4),
                    I::Else,
                    K(4),
                    K(4),
                    I::Call(4),
                    G(0),
                    I::Call(0),
                    G(1),
                    I::Call(0),
                    I::End,
                ],
                ..Adapter::default()
            },
            Adapter {
                ops: vec![G(0), G(1), G(2), I::Call(1)],
                ..Adapter::default()
            },
            Adapter {
                ops: vec![G(0), G(0), I::Call(0)],
                checks: vec![(2, 0)],
                ..Adapter::default()
            },
        ];
        change(&mut bodies);
        pool.merge_vector_edits(&p, &layout, &mut bodies, &spaces, &roots);
        (pool.hosts, bodies)
    };
    let (hosts, bodies) = run(|_| {});
    assert_eq!(
        hosts,
        [
            "vec_insert",
            "vec_del",
            "vec_len",
            "vec_new_from_linear_memory"
        ]
    );
    assert!(matches!(&bodies[0].ops[8..],
        [I::Call(3), K(4), G(0), I::Call(0), K(one), G(1), I::Call(0), I::End]
            if *one == u32val(1)));
    assert!(matches!(
        bodies[1].ops.as_slice(),
        [G(0), G(1), I::Call(1), G(1), G(2), I::Call(0)]
    ));
    assert_eq!(bodies[2].checks, [(2, 0)]);
    let reject = |change: fn(&mut [Adapter])| {
        let (hosts, bodies) = run(change);
        assert_eq!(hosts[0..2], ["vec_push_back", "vec_put"]);
        assert_eq!(bodies[1].ops.len(), 4);
    };
    reject(|b| b[0].ops[7] = K(u32val(1)));
    reject(|b| b[0].ops[11] = G(0));
    reject(|b| b[0].dynamic.push(6));
    reject(|b| b[1].ops[1] = G(2));
    reject(|b| b[2].checks.clear());
    reject(|b| {
        b[2].ops[2] = I::Call(1);
        b[2].checks[0].1 = 1;
    });
}
