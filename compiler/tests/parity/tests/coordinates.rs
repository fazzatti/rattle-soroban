use super::{
    groups::{generator, points},
    Pair,
};
use soroban_sdk::{
    crypto::{
        bls12_381::{Bls12381Fp, Bls12381Fp2, Bls12381Fr},
        bn254::{Bn254Fp, Bn254Fr},
    },
    Bytes, BytesN, Val, Vec, U256,
};

#[test]
fn canonical_scalars_survive_eager_and_deferred_conversion() {
    let pair = Pair::new("coordinates");
    let env = pair.env();
    for x in [
        U256::from_u32(env, 0),
        U256::from_u32(env, 11),
        U256::from_be_bytes(env, &Bytes::from_array(env, &[0xff; 32])),
    ] {
        let b = U256::from_u32(env, 2);
        let a = Bls12381Fr::from_u256(x.clone());
        let c = Bn254Fr::from_u256(x.clone());
        pair.returns("decode", ((&x, &x),), (&a, &c));
        pair.returns(
            "first",
            (Vec::from_array(env, [x.clone()]),),
            Some(c.to_u256()),
        );
        let k = Bls12381Fr::from_u256(b.clone());
        let j = Bn254Fr::from_u256(b.clone());
        pair.returns(
            "combine",
            (&x, &b),
            (a.clone() + k.clone(), a.clone() - k.clone(), a * k),
        );
        pair.returns(
            "add",
            (&x, &b),
            (c.clone() + j.clone(), c.clone() - j.clone(), c * j),
        );
    }
    pair.returns("first", (Vec::<Val>::new(env),), None::<U256>);
    pair.rejects("first", (Vec::from_array(env, [true]),));
}

#[test]
fn an_invalid_field_panics_only_after_a_successful_byte_decode() {
    let pair = Pair::new("coordinates");
    let env = pair.env();
    let a = BytesN::from_array(env, &[255u8; 48]);
    let z = BytesN::from_array(env, &[0u8; 48]);
    pair.returns("unpack", (z.clone(),), Some(z));
    pair.returns("unpack", (false,), None::<BytesN<48>>);
    pair.returns(
        "unpack",
        (Bytes::from_array(env, &[0; 47]),),
        None::<BytesN<48>>,
    );
    pair.rejects("unpack", (a,));
}

#[test]
fn declared_fields_validate_each_component_and_negate_nonzero_bytes() {
    let pair = Pair::new("coordinates");
    let e = pair.env();
    for v in [0u8, 1, 13, 23] {
        let a = Bn254Fp::from_array(e, &[v; 32]);
        let b = Bls12381Fp::from_array(e, &[v; 48]);
        let mut bytes = [0u8; 96];
        let start = if v == 1 { 48 } else { 0 };
        bytes[start..start + 48].fill(v);
        let c = Bls12381Fp2::from_array(e, &bytes);
        pair.returns("fields", (&a, &b, &c), (-&a, -&b, -&c));
    }
    let a = Bytes::from_array(e, &[0; 32]);
    let b = Bytes::from_array(e, &[0; 48]);
    let c = Bytes::from_array(e, &[0; 96]);
    pair.rejects("fields", (Bytes::from_array(e, &[255; 32]), &b, &c));
    pair.rejects("fields", (&a, Bytes::from_array(e, &[255; 48]), &c));
    for i in [0, 48] {
        let mut bad = c.clone();
        bad.set(i, 255);
        pair.rejects("fields", (&a, &b, bad));
    }
}

#[test]
fn point_operators_use_the_same_typed_sdk_services() {
    let pair = Pair::new("coordinates");
    let e = pair.env();
    let (x, y) = points(e);
    let z = generator(e);
    let b = Bls12381Fr::from_u256(U256::from_u32(e, 7));
    let n = Bn254Fr::from_u256(U256::from_u32(e, 7));
    pair.returns("reverse", (&x, &y, &z), (-&x, -&y, -&z));
    pair.returns("point", (&z, &n), z.clone() + z.clone() * n.clone());
    pair.returns(
        "both",
        (&x, &y, &b),
        (
            x.clone() + x.clone() * b.clone(),
            y.clone() + y.clone() * b.clone(),
        ),
    );
    let mut bad = Bytes::from_array(e, &[0; 64]);
    bad.set(32, 255);
    pair.rejects("reverse", (&x, &y, bad));
}
