//! Compare actual specialized Wasm against direct products and division.
//! Vary every input and host reply bit for fixed power-of-two rates,
//! then every pair of 32-bit operands at a decimal denominator.
use super::*;

fn bytes(d: u32) -> Vec<u8> {
    artifact(&format!(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl,Env,I256}};
        #[contract] pub struct Price;
        #[contractimpl] impl Price {{
            pub fn run(e:Env,x:i128,rate:u32)->Option<i128> reads {{}} {{
                I256::from_i128(&e,x).mul(&I256::from_i128(&e,rate as i128))
                    .div(&I256::from_i32(&e,{d})).to_i128()
            }}
        }}"
    ))
}

fn compare(wasm: &[u8], x: &BV, rate: &BV, oracle: impl FnOnce(BV) -> (BV, Bool)) -> Bool {
    let f = FORMATS[3];
    let mut trace = Trace {
        trap: Bool::and(&[f.valid(x), rate.extract(31, 0).eq(u32v(4))]).not(),
        events: vec![],
        replies: vec![],
    };
    let a = f.unpack(x, &mut trace);
    let (value, none) = oracle(a);
    let expected = f.pack(&value, &none, &mut trace);
    let m = Module::with_imports(wasm, f.imports);
    let (out, events) = m.scripted("run", &[x.clone(), rate.clone()], &trace.replies);
    trace.counterexample(out, &events, expected)
}

#[test]
fn arbitrary_signed_amounts_have_the_same_carry_rounding_and_overflow() {
    let x = BV::new_const("amount", 64);
    let tag = BV::new_const("tag", 32);
    let wasm = bytes(256);
    for rate in [1, 256, 65536, 1u32 << 31] {
        let diff = compare(&wasm, &x, &u32v(rate).concat(&tag), |a| {
            // Exact signed result at 160 bits. Multiplication and signed
            // division use Z3 operations with no digit decomposition.
            let wide = a
                .sign_ext(32)
                .bvmul(BV::from_u64(rate.into(), 160))
                .bvsdiv(BV::from_u64(256, 160));
            let q = wide.extract(127, 0);
            let overflow = q.sign_ext(32).ne(&wide);
            (q, overflow)
        });
        unsat(&format!("scaled rate {rate}"), diff);
    }
}

#[test]
fn decimal_basis_points_match_for_every_pair_of_unsigned_32_bit_inputs() {
    let a = BV::new_const("price", 32);
    let b = BV::new_const("points", 32);
    let x = a.zero_ext(24).concat(BV::from_u64(11, 8));
    let rate = b.concat(u32v(4));
    let diff = compare(&bytes(10000), &x, &rate, |_| {
        let q = a.zero_ext(32).bvmul(b.zero_ext(32)).bvudiv(word(10000));
        (q.zero_ext(64), Bool::from_bool(false))
    });
    unsat("basis points", diff);
}
