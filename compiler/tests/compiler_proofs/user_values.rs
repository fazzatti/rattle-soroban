//! Decode the produced Wasm for a concrete guest trait and its SDK
//! blanket implementations. No assumption is made on the ABI input word.
use super::*;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
enum Band { Off, Active }
impl TryFromVal<Env, u32> for Band {
    type Error = Error;
    fn try_from_val(_: &Env, n:&u32)->Result<Self,Self::Error> {
        if *n > 100 {Err(Error::from_contract_error(9))}
        else if *n == 0 {Ok(Self::Off)}
        else {Ok(Self::Active)}
    }
}
impl IntoVal<Env, u32> for Band {
    fn into_val(&self,_:&Env)->u32 {
        match self {Self::Off=>2,Self::Active=>7}
    }
}
#[contract] struct Meter;
#[contractimpl] impl Meter {
    pub fn checked(e:Env,n:u32)->u32 reads {} {
        let answer:Result<Band,Error>=n.try_into_val(&e);
        match answer {Ok(band)=>band.into_val(&e), Err(reason)=>reason.get_code()}
    }
    pub fn implicit(e:Env,n:u32)->u32 reads {} {
        let band:Band=n.into_val(&e);
        band.into_val(&e)
    }
}
"#;

#[test]
fn private_try_and_blanket_calls_preserve_payload_and_trap_boundary() {
    let bytes = artifact(SOURCE);
    let module = Module::parse(&bytes);
    let x = BV::new_const("wire", 64);
    let n = x.extract(63, 32);
    let bad = x.extract(31, 0).ne(u32v(4));
    let high = n.bvugt(u32v(100));
    let band = n.eq(u32v(0)).ite(&u32v(2), &u32v(7));
    for (export, tagged, trap) in [
        ("checked", high.ite(&u32v(9), &band), bad.clone()),
        ("implicit", band, Bool::or(&[bad, high])),
    ] {
        unsat(
            export,
            inequivalence(
                module.run(export, std::slice::from_ref(&x)),
                Outcome {
                    word: tagged.concat(u32v(4)),
                    trap,
                },
            ),
        );
    }
}

fn run(bytes: &[u8], name: &str, arg: u64) -> Option<u64> {
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let fun = instance.get_typed_func::<i64, i64>(&store, name).unwrap();
    fun.call(&mut store, arg as i64)
        .ok()
        .map(|value| value as u64)
}

#[test]
fn a_stricter_limit_has_a_single_distinguishing_input_and_replays_in_wasmi() {
    let original = artifact(SOURCE);
    let changed = artifact(&SOURCE.replace("*n > 100", "*n >= 100"));
    let x = BV::new_const("wire", 64);
    let boundary = 100u64 << 32 | 4;
    for (export, mutated) in [("checked", Some(9u64 << 32 | 4)), ("implicit", None)] {
        let observe = |bytes: &[u8]| Module::parse(bytes).run(export, std::slice::from_ref(&x));
        let changed_result = inequivalence(observe(&changed), observe(&original));
        let solver = solver_for(changed_result.clone());
        assert_eq!(solver.check(), SatResult::Sat);
        let input = solver
            .get_model()
            .unwrap()
            .eval(&x, true)
            .unwrap()
            .as_u64()
            .unwrap();
        assert_eq!(input, boundary);
        unsat(export, changed_result.xor(x.eq(word(boundary))));
        assert_eq!(run(&original, export, input), Some(7u64 << 32 | 4));
        assert_eq!(run(&changed, export, input), mutated);
    }
}

// Both instances have the same Rust shape and the same wire tags. Only
// the const argument distinguishes the acceptance policies. Quantify over
// every input word, including malformed tags, and identify the entire set
// of inputs for which selecting the wrong specialization changes behavior.
#[test]
fn private_conversion_specializations_cannot_alias_their_limits() {
    let source = r#"#![dialect(Rust)]
    #![soroban]
    enum Gate<const MAX:u32>{ Closed, Open }
    impl<const MAX:u32> TryFromVal<Env,u32> for Gate<MAX> {
        type Error=Error;
        fn try_from_val(_:&Env,n:&u32)->Result<Self,Self::Error>{
            if *n>MAX {Err(Error::from_contract_error(9))}
            else if *n==0 {Ok(Self::Closed)}
            else {Ok(Self::Open)}
        }
    }
    impl<const MAX:u32> IntoVal<Env,u32> for Gate<MAX> {
        fn into_val(&self,_:&Env)->u32{
            match self{Self::Closed=>0,Self::Open=>1}
        }
    }
    #[contract] struct Doors;
    #[contractimpl] impl Doors {
        pub fn low(e:Env,n:u32)->u32 reads {} {
            let r:Result<Gate<4>,Error>=n.try_into_val(&e);
            match r {Ok(g)=>g.into_val(&e), Err(err)=>err.get_code()}
        }
        pub fn high(e:Env,n:u32)->u32 reads {} {
            let r:Result<Gate<7>,Error>=n.try_into_val(&e);
            match r {Ok(g)=>g.into_val(&e), Err(err)=>err.get_code()}
        }
    }"#;
    let bytes = artifact(source);
    let module = Module::parse(&bytes);
    let x = BV::new_const("wire", 64);
    let value = x.extract(63, 32);
    let valid = x.extract(31, 0).eq(u32v(4));
    let valid_code = value.eq(u32v(0)).ite(&u32v(0), &u32v(1));
    let result = |name| module.run(name, std::slice::from_ref(&x));
    for (name, limit) in [("low", 4), ("high", 7)] {
        let code = value.bvugt(u32v(limit)).ite(&u32v(9), &valid_code);
        unsat(
            name,
            inequivalence(
                result(name),
                Outcome {
                    word: code.concat(u32v(4)),
                    trap: valid.not(),
                },
            ),
        );
    }
    let mismatch = inequivalence(result("low"), result("high"));
    let between = Bool::and(&[valid, value.bvugt(u32v(4)), value.bvule(u32v(7))]);
    unsat("specialization witness set", mismatch.xor(&between));
    let solver = solver_for(mismatch);
    assert_eq!(solver.check(), SatResult::Sat);
    let raw = solver
        .get_model()
        .unwrap()
        .eval(&x, true)
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(run(&bytes, "low", raw), Some((9u64 << 32) | 4));
    assert_eq!(run(&bytes, "high", raw), Some((1u64 << 32) | 4));
}
