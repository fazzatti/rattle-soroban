//! The pinned XDR encoder is independent of the prover's integer model.
use super::*;
use stellar_xdr::{
    Duration, Int128Parts, Int256Parts, Limits, ScVal, TimePoint, UInt128Parts, UInt256Parts,
    WriteXdr,
};

fn compare(t: Ty, number: impl ToString, expected: ScVal) {
    let data = expected.to_xdr(Limits::none()).unwrap();
    let mut word = Value::atom(Ty::Val, Int::from(0));
    word.term = Rc::new(Term::Wrapped(Value::constant(t, &number.to_string())));
    let layout = scalar(&word).unwrap();
    assert_eq!(layout.len().as_u64().unwrap(), data.len() as u64);
    for (i, b) in data.into_iter().enumerate() {
        let index = Value::constant(Ty::U32, &i.to_string());
        let got = layout.byte(&index).raw.as_u64().unwrap();
        assert_eq!(got, u64::from(b), "{expected:?} byte {i}");
    }
}

#[test]
fn scalar_widths_and_every_network_octet_match_the_xdr_encoder() {
    compare(Ty::Void, 0, ScVal::Void);
    compare(Ty::Bool, 1, ScVal::Bool(true));
    compare(Ty::Bool, 0, ScVal::Bool(false));
    compare(Ty::U32, 0x81fe_0203u32, ScVal::U32(0x81fe_0203));
    compare(Ty::I32, -76543, ScVal::I32(-76543));
    compare(Ty::U64, u64::MAX, ScVal::U64(u64::MAX));
    compare(Ty::I64, i64::MIN, ScVal::I64(i64::MIN));
    compare(
        Ty::Timepoint,
        0x1234_5678_9abc_def0u64,
        ScVal::Timepoint(TimePoint(0x1234_5678_9abc_def0)),
    );
    compare(
        Ty::Duration,
        1u64 << 56,
        ScVal::Duration(Duration(1u64 << 56)),
    );
    compare(
        Ty::U128,
        (1u128 << 127) + 257,
        ScVal::U128(UInt128Parts {
            hi: 1 << 63,
            lo: 257,
        }),
    );
    compare(
        Ty::I128,
        i128::MIN + 9,
        ScVal::I128(Int128Parts {
            hi: i64::MIN,
            lo: 9,
        }),
    );
    compare(
        Ty::U256,
        ethnum::U256::from_words(1u128 << 127, 0x8207),
        ScVal::U256(UInt256Parts {
            hi_hi: 1 << 63,
            hi_lo: 0,
            lo_hi: 0,
            lo_lo: 0x8207,
        }),
    );
    compare(
        Ty::I256,
        ethnum::I256::MIN + 4711,
        ScVal::I256(Int256Parts {
            hi_hi: i64::MIN,
            hi_lo: 0,
            lo_hi: 0,
            lo_lo: 4711,
        }),
    );
}

#[test]
fn a_bare_word_or_unrelated_object_has_no_fixed_scalar_layout() {
    let mut opaque = Value::atom(Ty::Val, Int::from(4));
    assert!(scalar(&opaque).is_none());
    opaque.term = Rc::new(Term::Wrapped(Value::atom(Ty::Bytes, Int::from(3))));
    assert!(scalar(&opaque).is_none());
}
