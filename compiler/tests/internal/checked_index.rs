use super::*;
use wasmparser::{Operator, Parser, Payload};

const OFFSET: &str = "let row=[a,b]; let part=&row[1..n as usize]; part[0]";
const DYNAMIC: &str = "let row=[a,b];let part=&row[..n as usize];part[(a&1) as usize]";
const UPDATE: &str = "let mut row=[a,b];let part=&mut row[1..n as usize];part[0]^=a;row[1]";

fn source(body: &str) -> Program {
    crate::soroban::build(&format!(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn run(a:u32,b:u32,n:u32)->u32 {{ {body} }}"
    ))
    .unwrap()
}

#[test]
fn erased_guards_replay_each_slot_view_index_and_assertion() {
    for (body, width) in [
        (OFFSET, 4),
        (DYNAMIC, 4),
        (
            "let row=[a as u8,b as u8];let part=&row[..n as usize];part[a as usize] as u32",
            4,
        ),
        (UPDATE, 7),
    ] {
        let mut p = source(body);
        let original = p.methods[0].code.clone();
        let (bytes, layout) = encode(&p).unwrap();
        let erased = layout.sites[0]
            .iter()
            .filter_map(|s| match s.action {
                Action::CheckedRead(n) => Some(n),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(erased, [width], "{body}");
        lift::decode(&mut p, &bytes).unwrap();
        assert_eq!(p.methods[0].code, original, "{body}");
    }
}

#[test]
fn chunk_folds_and_compound_updates_use_the_retained_read() {
    let p = crate::soroban::build(include_str!("../parity/mosaic/contract.rt")).unwrap();
    let (_, layout) = encode(&p).unwrap();
    for (name, width) in [("blocks", 4), ("stamp", 7)] {
        let index = p.methods.iter().position(|m| m.name == name).unwrap();
        assert!(
            layout.sites[index]
                .iter()
                .any(|s| matches!(s.action, Action::CheckedRead(n) if n == width)),
            "{name}"
        );
    }
}

fn fragment(body: &str, width: usize) -> Code {
    let p = source(body);
    let space = &Space::plans(&p)[0];
    p.methods[0]
        .code
        .windows(PREFIX + width)
        .find(|steps| space.checked_read(steps).is_some())
        .unwrap()
        .to_vec()
}

#[test]
fn distinct_slots_writes_and_changed_comparisons_keep_the_early_trap() {
    let steps = fragment(DYNAMIC, 4);
    let space = Space {
        enabled: true,
        ..Space::default()
    };
    assert!(space.checked_read(&steps).is_some());
    assert_eq!(steps[0], steps[PREFIX + 2]);
    assert!(matches!(steps[0], Step::Get(_)));
    let reject = |i: usize, step| {
        let mut changed = steps.clone();
        changed[i] = step;
        assert!(space.checked_read(&changed).is_none(), "{i}");
    };
    reject(0, Step::Get(99));
    reject(1, Step::Get(99));
    reject(
        4,
        Step::Call(Call {
            op: Op::Arithmetic("<=".into()),
            args: vec![Ty::U32; 2],
            ret: Ty::Bool,
        }),
    );
    reject(
        5,
        Step::Call(Call {
            op: Op::Assert,
            args: vec![Ty::Bool],
            ret: Ty::U32,
        }),
    );
    reject(PREFIX, Step::Get(99));
    reject(PREFIX + 2, steps[1].clone());
    reject(
        PREFIX + 2,
        Step::Call(Call {
            op: Op::Literal("-1".into()),
            args: vec![],
            ret: Ty::U32,
        }),
    );
    for barrier in [Step::Set(1), Step::Invoke("other".into()), Step::Return] {
        let mut changed = steps.clone();
        changed.insert(PREFIX, barrier);
        assert!(space.checked_read(&changed).is_none());
    }
    let mut compound = fragment(UPDATE, 7);
    compound[PREFIX] = Step::Get(99);
    assert!(space.checked_read(&compound).is_none());
    compound.truncate(PREFIX + 4);
    assert!(space.checked_read(&compound).is_none());
}

#[test]
fn a_materialized_or_untyped_view_never_justifies_skipping_an_assertion() {
    let steps = fragment(OFFSET, 4);
    let Step::Call(view) = &steps[PREFIX + 1] else {
        panic!()
    };
    assert!(Space::default().checked_read(&steps).is_none());
    for plan in [
        Space {
            enabled: true,
            fixed: true,
            ..Space::default()
        },
        Space {
            enabled: true,
            output: Some(view.clone()),
            ..Space::default()
        },
    ] {
        assert!(plan.checked_read(&steps).is_none());
    }
    let mut access = steps[PREFIX..].to_vec();
    let reject = |i: usize, f: fn(&mut Call)| {
        let mut changed = access.clone();
        let Step::Call(c) = &mut changed[i] else {
            panic!()
        };
        f(c);
        assert!(restore(&mut changed, 4).is_err());
    };
    reject(1, |view| view.op = Op::Convert);
    reject(1, |view| view.args = vec![Ty::Bytes]);
    reject(1, |view| view.ret = Ty::Bytes);
    reject(3, |read| read.op = Op::Host("vec_put".into()));
    reject(3, |read| read.args[1] = Ty::I32);
    reject(3, |read| read.ret = Ty::I32);
    assert!(restore(&mut access, 7).is_err());
    assert!(restore(&mut access, 3).is_err());
}

#[test]
fn canonical_replay_rejects_a_changed_private_read_bound() {
    let mut p = source(OFFSET);
    let mut bytes = emit(&p).unwrap();
    let mut checks = vec![];
    for section in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = section.unwrap() {
            for step in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (op, at) = step.unwrap();
                if matches!(op, Operator::I64GeU) {
                    checks.push(at);
                }
            }
        }
    }
    assert_eq!(checks.len(), 1);
    bytes[checks[0]] = 0x54; // i64.lt_u
    assert!(lift::decode(&mut p, &bytes).is_err());
}
