use super::*;

#[path = "record_arguments.rs"]
mod record_arguments;

fn program(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn plans(p: &Program) -> Vec<Space> {
    let mut spaces = Space::plans(p);
    Space::prepare_writebacks(p, &mut spaces);
    Space::plan_records(p, &mut spaces);
    spaces
}

fn snapshot(body: &str, extra: &str) -> Program {
    program(&format!(
        r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{{contract, contracttype, contractimpl, Env}};
#[contracttype] pub struct Row {{ pub z: i128, pub a: u32 }}
fn load(env: &Env, k: u32) -> Row {{
    let row = env.storage().temporary().get::<_, Row>(&k)
        .unwrap_or(Row {{ z: 12, a: 14 }});
    if row.a < env.ledger().sequence() {{ Row {{ a: 41, z: 42 }} }} else {{ row }}
}}
{extra}
#[contract] pub struct C;
#[contractimpl] impl C {{
    pub fn run(env: Env, k: u32) -> i128 {{ {body} }}
}}
"#
    ))
}

fn has_read(space: &Space) -> bool {
    space.records.iter().any(|c| lookup(c).is_some())
}

fn position(p: &Program, name: &str) -> usize {
    p.methods.iter().position(|m| m.name == name).unwrap()
}

fn map_imports(bytes: &[u8]) -> BTreeSet<&str> {
    let mut imports = BTreeSet::new();
    for section in wasmparser::Parser::new(0).parse_all(bytes) {
        if let wasmparser::Payload::ImportSection(entries) = section.unwrap() {
            for entry in entries {
                let entry = entry.unwrap();
                if entry.module == "m" {
                    imports.insert(entry.name);
                }
            }
        }
    }
    imports
}

#[test]
fn the_token_keeps_typed_keys_and_distinct_live_and_fallback_buffers() {
    let mut p = program(include_str!("../../../examples/sep41/token.rt"));
    let spaces = plans(&p);
    let loader = &spaces[position(&p, "allowance_data")];
    assert!(has_read(loader));
    assert_eq!(loader.offsets.len(), 3);
    assert!(loader.offsets.iter().all(|&(at, n)| at % 8 == 0 && n == 2));
    assert_eq!(
        loader
            .offsets
            .iter()
            .map(|t| t.0)
            .collect::<BTreeSet<_>>()
            .len(),
        3
    );
    for name in ["allowance_data", "set_allowance"] {
        let space = &spaces[position(&p, name)];
        assert!(space
            .records
            .iter()
            .any(|c| matches!(&c.op, Op::Variant(s) if s == "Allowance")));
        assert!(space
            .records
            .iter()
            .any(|c| matches!(&c.op, Op::Field(s) if s == "1")));
    }
    for name in ["allowance", "spend"] {
        let space = &spaces[position(&p, name)];
        assert!(space
            .records
            .iter()
            .any(|c| matches!(&c.op, Op::Field(s) if s == "amount")));
    }
    let metadata = &spaces[position(&p, "metadata")];
    assert!(has_read(metadata));
    assert_eq!(metadata.offsets.len(), 1);
    for name in ["decimals", "name", "symbol"] {
        let reader = &spaces[position(&p, name)];
        assert!(reader
            .records
            .iter()
            .any(|c| matches!(&c.op, Op::Field(key) if key == name)));
    }
    let raw: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    let (bytes, layout) = encode(&p).unwrap();
    // Metadata projections need no map_get. Every sparse event value,
    // including the guarded muxed identifier, is present on publication.
    assert_eq!(map_imports(&bytes), BTreeSet::from(["9", "c"]));
    // All new descriptors are private adapters. The stored allowance
    // still goes through a real dense SDK map constructor.
    assert!(layout.helpers.iter().any(|h|
        matches!(h,Helper::Typed(c) if matches!(&c.op,Op::Pack(_)) && c.ret==Ty::Named("AllowanceData".into()))));
    lift::decode(&mut p, &bytes).unwrap();
    for (method, original) in p.methods.iter().zip(raw) {
        assert_eq!(method.code, original, "replay changed {}", method.name);
    }
}

#[test]
fn a_metadata_view_checks_even_unread_string_fields_before_projection() {
    let p = program(include_str!("../../../examples/sep41/token.rt"));
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body::new(&mut pool, &mut layout, &p.defs, 2);
    body.unpack_view(0, 1, &Ty::Named("Metadata".into()));
    let checked: Vec<_> = body
        .code
        .checks
        .iter()
        .map(|&(_, id)| {
            let Helper::Typed(check) = &body.layout.helpers[id as usize] else {
                panic!()
            };
            assert_eq!(check.op, Op::Check);
            check.ret.clone()
        })
        .collect();
    assert_eq!(checked, [Ty::U32, Ty::String, Ty::String]);
    assert_eq!(pool.hosts, ["sparse_map_unpack_to_linear_memory"]);
}

#[test]
fn only_the_exact_false_guard_is_a_diverging_record_producer() {
    for (condition, diverges) in [
        (Expr::literal(Ty::Bool, 0), true),
        (Expr::literal(Ty::Bool, 1), false),
        (Expr::one(Ty::Bool, Step::Get(0)), false),
    ] {
        // Only probe the planner with these synthetic alternate producers.
        let mut p = snapshot("load(&env,k).z", "");
        let id = position(&p, "load");
        let fail = Expr::call(
            Op::Guard(Some(7), None),
            vec![condition],
            Ty::Named("Row".into()),
        );
        p.methods[id].code.push(Step::Block(fail.code));
        let mut spaces = Vec::new();
        spaces.resize_with(p.methods.len(), Space::default);
        Space::plan_records(&p, &mut spaces);
        assert_eq!(has_read(&spaces[id]), diverges);
    }
}

#[test]
fn sharing_preserves_optional_event_omission_and_dense_record_void_fields() {
    for (publish, field, value, imports) in [
        (
            "if x.is_some() { Seen { value: x }.publish(&env); }",
            "u32",
            "7",
            vec!["9"],
        ),
        (
            "if y.is_some() { Seen { value: x }.publish(&env); }",
            "u32",
            "7",
            vec!["b"],
        ),
        (
            "if x.is_some() { Seen { value: x }.publish(&env); } Seen { value: x }.publish(&env);",
            "u32",
            "7",
            vec!["b"],
        ),
        (
            "Seen { value: x }.publish(&env);",
            "Option<u32>",
            "y",
            vec!["9", "b"],
        ),
        (
            "host::map_new_from_linear_memory(0,0,0); Seen { value: x }.publish(&env);",
            "u32",
            "7",
            vec!["9", "b"],
        ),
    ] {
        let mut p = program(&format!(
            r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{{contract, contractimpl, contractevent, contracttype, Env, Event}};
#[contractevent] pub struct Seen {{ pub value: Option<u32> }}
#[contracttype] pub struct Receipt {{ pub value: {field} }}
#[contract] pub struct C;
#[contractimpl] impl C {{
    pub fn run(env: Env, x: Option<u32>, y: Option<u32>) -> Receipt {{
        {publish}
        Receipt {{ value: {value} }}
    }}
}}"#
        ));
        let original = p.methods[position(&p, "run")].code.clone();
        let bytes = emit(&p).unwrap();
        assert_eq!(
            map_imports(&bytes),
            imports.into_iter().collect(),
            "{publish}"
        );
        lift::decode(&mut p, &bytes).unwrap();
        assert_eq!(p.methods[position(&p, "run")].code, original);
    }
}

#[test]
fn a_rewritten_guarded_slot_cannot_authorize_a_dense_publish() {
    // Probe an isolated adapter plan. The opaque decoder needs dense even
    // if the event changes: a missing field may have decoded to Void.
    let mut p = snapshot("load(&env,k).z", "");
    let run = position(&p, "run");
    let event = Call {
        op: Op::Event("Seen".into()),
        args: vec![Ty::U32.optional()],
        ret: Ty::Void,
    };
    let mut layout = Layout::default();
    layout.intern(Helper::Typed(event.clone()));
    layout.intern(Helper::Typed(Call {
        op: Op::Check,
        args: vec![Ty::Val],
        ret: Ty::Named("Row".into()),
    }));
    for changed in [false, true] {
        let mut publish = vec![Step::Get(2), Step::Call(event.clone())];
        if changed {
            publish.splice(..0, [Step::Get(3), Step::Set(2)]);
        }
        p.methods[run].code = vec![Step::While(
            vec![],
            vec![Step::Block(vec![
                Step::Get(2),
                Step::Call(Call {
                    op: Op::IsSome,
                    args: event.args.clone(),
                    ret: Ty::Bool,
                }),
                Step::If(publish, vec![]),
            ])],
        )];
        let mut pool = Pool {
            hosts: vec![
                "sparse_map_new_from_linear_memory",
                "map_new_from_linear_memory",
            ],
            ..Pool::default()
        };
        let mut bodies = [
            Adapter {
                ops: vec![I::Call(0)],
                ..Adapter::default()
            },
            // The internal call shares the sparse import's provisional ID.
            Adapter {
                ops: vec![I::Call(0), I::Call(1)],
                checks: vec![(0, 0)],
                ..Adapter::default()
            },
        ];
        pool.merge_record_constructors(&p, &layout, &mut bodies);
        assert_eq!(pool.hosts.len(), if changed { 2 } else { 1 });
        assert_eq!(bodies[1].checks, [(0, 0)]);
        assert!(
            matches!(&bodies[1].ops[..], [I::Call(0), I::Call(id)] if *id == u32::from(changed))
        );
    }
}

#[test]
fn a_view_never_reaches_a_second_loader_call_an_observer_or_an_escape() {
    let good = "let r=load(&env,k); r.z";
    let p = snapshot(good, "");
    let id = position(&p, "load");
    assert!(has_read(&plans(&p)[id]));
    for (body, extra) in [
        ("let a=load(&env,k); let b=load(&env,k + 1); a.z+b.z", ""),
        ("let a=load(&env,k); let b=again(&env,k); a.z+b",
            "fn again(env: &Env,k:u32)->i128{load(env,k).z}"),
        ("let a=load(&env,k); env.storage().persistent().set(&k,&a); a.z", ""),
        ("let a=load(&env,k); use_it(a)", "fn use_it(row: Row)->i128 { row.z }"),
        ("let mut n = 0u32; let mut sum = 0i128; while n < k { sum += load(&env,n).z; n += 1; } sum", ""),
        ("let a=load(&env,k); let b=Row{a:0,z:1}; a.z+b.z", ""),
    ] {
        let p=snapshot(body,extra);
        assert!(!has_read(&plans(&p)[position(&p,"load")]),"{body}");
    }
    let mut p = snapshot(good, "");
    let run = position(&p, "run");
    // Even an observer in a different procedure in this component must
    // disable *all* allocation changes, including private key forwarding.
    p.methods[run].code.push(Step::Call(Call {
        op: Op::Wire(Wire::Payload),
        args: vec![Ty::Val],
        ret: Ty::U64,
    }));
    assert!(!has_read(&plans(&p)[id]));
}

#[test]
fn live_records_are_outside_the_buffer_of_an_intervening_helper() {
    let mut p = snapshot(
        "let r=load(&env,k); let n=touch(&env,k); if n==k { r.z } else { 0 }",
        "#[contracttype] pub struct Other { pub a: u32, pub b: u32 }
         fn touch(env:&Env,k:u32)->u32 {
             let row=env.storage().persistent().get::<_,Other>(&k)
                 .unwrap_or(Other { a: 0, b: 1 });
             row.a
         }",
    );
    let spaces = plans(&p);
    let loader = &spaces[position(&p, "load")];
    let scratch = &spaces[position(&p, "touch")];
    assert!(has_read(loader) && has_read(scratch));
    assert!(!loader.offsets.is_empty() && !scratch.offsets.is_empty());
    // Both the SDK result and its eager default are live across the call.
    // Either helper may be emitted first, but their slots must not overlap.
    for &(at, n) in &loader.offsets {
        for &(other, m) in &scratch.offsets {
            assert!(at + n * 8 <= other || other + m * 8 <= at);
        }
    }
    let before: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    for (m, original) in p.methods.iter().zip(before) {
        assert_eq!(m.code, original);
    }
}

#[test]
fn untrusted_carriers_loops_cycles_and_exhausted_frames_keep_dense_records() {
    let good = "load(&env,k).z";
    for step in [
        Step::Invoke("load".into()),
        // The intermediate scalar reader passes the signature check. Its
        // path back to this loader must still rule out a private return.
        Step::Invoke("run".into()),
        Step::While(vec![], vec![]),
        Step::Call(Call {
            op: Op::Unwrap,
            args: vec![Ty::Result(
                Box::new(Ty::Named("Row".into())),
                Box::new(Ty::Error),
            )],
            ret: Ty::Named("Row".into()),
        }),
    ] {
        // Perturb the typed graph only to test plan rejection. These
        // impossible/recursive bodies never reach Wasm emission.
        let mut p = snapshot(good, "");
        let id = position(&p, "load");
        p.methods[id].code.push(step);
        let mut spaces = Vec::new();
        spaces.resize_with(p.methods.len(), Space::default);
        Space::plan_records(&p, &mut spaces);
        assert!(!has_read(&spaces[id]));
    }
    let p = snapshot(good, "");
    let id = position(&p, "load");
    let mut spaces = Space::plans(&p);
    spaces[position(&p, "run")].bytes = 65536;
    Space::plan_records(&p, &mut spaces);
    assert!(!has_read(&spaces[id]));
    let name = Ty::Named("Row".into());
    let option = name.clone().optional();
    for (op, ret) in [(Op::Unwrap, name.clone()), (Op::IsSome, Ty::Bool)] {
        assert!(optional(
            &Call {
                op,
                args: vec![option.clone()],
                ret
            },
            &name
        ));
    }
    assert!(!optional(
        &Call {
            op: Op::Convert,
            args: vec![option],
            ret: Ty::Val
        },
        &name
    ));
    assert!(flat(&p.defs, &Ty::U32).is_none());
    let mut defs = Defs::default();
    defs.types.insert(
        "Bad".into(),
        Data::Struct(vec![("value".into(), Ty::Option(Box::new(Ty::I128)))]),
    );
    assert!(flat(&defs, &Ty::Named("Bad".into())).is_none());
    defs.types.insert("Bad".into(), Data::TupleStruct(vec![]));
    assert!(flat(&defs, &Ty::Named("Bad".into())).is_none());
}
