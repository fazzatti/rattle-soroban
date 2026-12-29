//! A round trip through an unmodified buffer should retain both the type
//! and the numerical value. Equal widths cannot identify an XDR arm.
use crate::{model, rejected};

fn codec(t: &str, body: &str, condition: &str) -> String {
    format!(
        r#"
    use soroban_sdk::xdr::{{ToXdr,FromXdr}};
    #[contractimpl] impl Test {{
        pub fn apply(e:Env, n:{t})->{t}
            requires {{ true }}
            reads {{}}
            ensures {{ {condition} }}
        {{
            let b=<{t} as ToXdr>::to_xdr(n,&e);
            {body}
        }}
    }}
    "#
    )
}

#[test]
fn round_trips_have_the_specified_width_discriminant_and_value() {
    use stellar_xdr::ScVal;
    for (ty, value, size) in [
        ("bool", ScVal::Bool(true), 8),
        ("u32", ScVal::U32(0), 8),
        ("i32", ScVal::I32(0), 8),
        ("u64", ScVal::U64(0), 12),
        ("i64", ScVal::I64(0), 12),
        ("Timepoint", ScVal::Timepoint(0u64.into()), 12),
        ("Duration", ScVal::Duration(0u64.into()), 12),
        ("u128", ScVal::U128(Default::default()), 20),
        ("i128", ScVal::I128(Default::default()), 20),
        ("U256", ScVal::U256(Default::default()), 36),
        ("I256", ScVal::I256(Default::default()), 36),
    ] {
        let tag = value.discriminant() as u32;
        let body=format!("assert!(b.len()=={size});assert!(b.get_unchecked(3)=={tag}u8);<{ty} as FromXdr>::from_xdr(&e,&b).unwrap()");
        model(&codec(ty, &body, "result==n"));
    }
}

#[test]
fn equal_width_is_insufficient_to_decode_a_different_discriminant() {
    model(&codec(
        "u32",
        "assert!(i32::from_xdr(&e,&b).is_err());u32::from_xdr(&e,&b.slice(0..8)).unwrap()",
        "result==n",
    ));
}

#[test]
fn read_scalar_bytes_in_network_order() {
    model(&codec("i32","assert!(b.get_unchecked(0)==0);assert!(b.get_unchecked(4)==(n>>24) as u8);assert!(b.get_unchecked(7)==n as u8);n","result==n"));
    model(&codec(
        "bool",
        "assert!(b.get_unchecked(7)==(if n {1u8} else {0u8}));n",
        "result==n",
    ));
}

#[test]
fn edited_buffers_and_mistaken_tag_claims_are_not_proved() {
    for body in [
        "assert!(b.get_unchecked(3)==4u8);n",
        "assert!(b.get_unchecked(7)==(n >> 24) as u8);n",
        "let mut changed=b;changed.set(7,0);u32::from_xdr(&e,&changed).unwrap()",
        "u32::from_xdr(&e,&b.slice(0..7)).unwrap()",
        "u32::from_xdr(&e,&b.slice(1..8)).unwrap()",
        "let other=7u32.to_xdr(&e);u32::from_xdr(&e,&other).unwrap()",
    ] {
        rejected(&codec("u32", body, "result==n"));
    }
}
