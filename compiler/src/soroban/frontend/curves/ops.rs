//! Lower SDK operator spellings to the same host entry points as the
//! corresponding methods. Negation has the SDK's byte-level behavior,
//! including a width check, canonical field decoding and a zero case.
use super::*;

pub(in super::super) fn rhs(kind: Wrapper, op: &str) -> Ty {
    Ty::Curve(match (kind, op) {
        (Bls12381G1Affine | Bls12381G2Affine, "*") => Bls12381Fr,
        (Bn254G1Affine, "*") => Bn254Fr,
        _ => kind,
    })
}

pub(in super::super) fn binary(kind: Wrapper, op: &str, left: Expr, right: Expr) -> Res<Expr> {
    let right = right.expect(&rhs(kind, op))?;
    let method = match (kind, op) {
        (Bls12381G1Affine | Bn254G1Affine, "+") => "g1_add",
        (Bls12381G2Affine, "+") => "g2_add",
        (Bls12381G1Affine | Bn254G1Affine, "*") => "g1_mul",
        (Bls12381G2Affine, "*") => "g2_mul",
        (Bls12381Fr | Bn254Fr, "+") => "fr_add",
        (Bls12381Fr | Bn254Fr, "-") => "fr_sub",
        (Bls12381Fr | Bn254Fr, "*") => "fr_mul",
        _ => return Err(format!("invalid operation {op} for {kind:?}")),
    };
    Ok(host_expr(
        &format!("{}_{method}", kind.service()),
        vec![left, right],
        Ty::Curve(kind),
    ))
}

pub(in super::super) fn negative(kind: Wrapper, v: Expr) -> Res<Expr> {
    if kind.layout().is_none() {
        return Err(format!("SDK negation is unavailable for {kind:?}"));
    }
    Ok(Expr::call(Op::SdkNeg(kind), vec![v], Ty::Curve(kind)))
}
