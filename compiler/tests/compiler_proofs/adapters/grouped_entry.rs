//! Inspect the physical operands and prove the complete export over raw,
//! untrusted words. In particular, reserved bits count even when tags agree.
use super::*;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub struct Grouped;
#[contractimpl] impl Grouped{
    pub fn unsigned(a:u32,b:u32,c:u32,d:u32,e:u32)->u32 reads {} {
        a.wrapping_sub(b).wrapping_add(c).wrapping_sub(d).wrapping_add(e)
    }
    pub fn signed(flag:bool,x:i32,y:i32,z:i32)->i32 reads {}{
        if flag {z.wrapping_sub(x)} else {y.wrapping_sub(z)}
    }
}"#;

fn mismatch_unsigned(m: &Module<'_>, args: &[BV; 5]) -> Bool {
    let [a, b, c, d, e] = args.each_ref().map(|x| x.extract(63, 32));
    inequivalence(
        m.run("unsigned", args),
        Outcome {
            word: a.bvsub(&b).bvadd(&c).bvsub(&d).bvadd(&e).concat(u32v(4)),
            trap: Bool::or(&args.each_ref().map(|x| x.extract(31, 0).ne(u32v(4)))),
        },
    )
}

#[test]
fn every_integer_and_reserved_bit_is_checked_after_the_boolean() {
    let bytes = artifact(SOURCE);
    let m = Module::parse(&bytes);
    let args = ["a", "b", "c", "d", "e"].map(|s| BV::new_const(s, 64));
    for (name, n) in [("unsigned", 5), ("signed", 3)] {
        let ops = body(&m, m.exports[name]);
        assert_eq!(
            ops.iter()
                .skip_while(|(op, _)| !matches!(op, Op::I64Xor))
                .take_while(|(op, _)| !matches!(op, Op::I32WrapI64))
                .filter(|(op, _)| matches!(op, Op::I64Or))
                .count(),
            n - 1
        );
        assert_eq!(
            ops.iter()
                .filter(|(op, _)| matches!(op, Op::I64Xor))
                .count(),
            n
        );
    }
    unsat(
        "five unsigned tags and ordered payloads",
        mismatch_unsigned(&m, &args),
    );
    let [flag, x, y, z] = ["flag", "x", "y", "z"].map(|s| BV::new_const(s, 64));
    let trap = Bool::or(&[
        flag.bvugt(word(1)),
        x.extract(31, 0).ne(u32v(5)),
        y.extract(31, 0).ne(u32v(5)),
        z.extract(31, 0).ne(u32v(5)),
    ]);
    let [a, b, c] = [&x, &y, &z].map(|v| v.extract(63, 32));
    let result = flag.eq(word(1)).ite(&c.bvsub(&a), &b.bvsub(&c));
    unsat(
        "leading boolean and all three signed tags",
        inequivalence(
            m.run("signed", &[flag, x, y, z]),
            Outcome {
                word: result.concat(u32v(5)),
                trap,
            },
        ),
    );
}

fn invoke(bytes: &[u8], args: [u64; 5]) -> Result<i64, wasmi::Error> {
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let entry = instance
        .get_typed_func::<(i64, i64, i64, i64, i64), i64>(&store, "unsigned")
        .unwrap();
    let [a, b, c, d, e] = args.map(|n| n as i64);
    entry.call(&mut store, (a, b, c, d, e))
}

#[test]
fn an_xor_mutation_accepts_identical_errors_in_the_first_two_words() {
    let bytes = artifact(SOURCE);
    let module = Module::parse(&bytes);
    let at = body(&module, module.exports["unsigned"])
        .into_iter()
        .find(|(op, _)| matches!(op, Op::I64Or))
        .unwrap()
        .1;
    let mut wrong = bytes.clone();
    assert_eq!(wrong[at], 0x84);
    wrong[at] = 0x85;
    let args = ["a", "b", "c", "d", "e"].map(|s| BV::new_const(s, 64));
    let raw = [0x80000004, 0x80000004, 4, 4, 4];
    let bad = Bool::and(&std::array::from_fn::<_, 5, _>(|i| {
        args[i].extract(31, 0).eq(u32v(raw[i]))
    }));
    let sample = witness(mismatch_unsigned(&Module::parse(&wrong), &args), bad, &args);
    assert!(invoke(&bytes, sample).is_err());
    assert!(invoke(&wrong, sample).is_ok());
}
