//! Fixed Soroban wire representations of SDK crypto wrappers. Two wrappers
//! with the same byte width are still different source types.
use super::Ty;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wrapper {
    Bls12381G1Affine,
    Bls12381G2Affine,
    Bls12381Fp,
    Bls12381Fp2,
    Bls12381Fr,
    Bn254G1Affine,
    Bn254G2Affine,
    Bn254Fp,
    Bn254Fr,
}

impl Wrapper {
    pub fn parse(name: &str) -> Option<Self> {
        use Wrapper::*;
        Some(match name {
            "Bls12381G1Affine" => Bls12381G1Affine,
            "Bls12381G2Affine" => Bls12381G2Affine,
            "Bls12381Fp" => Bls12381Fp,
            "Bls12381Fp2" => Bls12381Fp2,
            "Bls12381Fr" => Bls12381Fr,
            "Bn254G1Affine" => Bn254G1Affine,
            "Bn254G2Affine" => Bn254G2Affine,
            "Bn254Fp" => Bn254Fp,
            "Bn254Fr" => Bn254Fr,
            _ => return None,
        })
    }

    pub fn service(self) -> &'static str {
        use Wrapper::*;
        match self {
            Bn254G1Affine | Bn254G2Affine | Bn254Fp | Bn254Fr => "bn254",
            _ => "bls12_381",
        }
    }

    pub fn wire(self) -> Ty {
        use Wrapper::*;
        match self {
            Bls12381G1Affine | Bls12381Fp2 => Ty::BytesN(96),
            Bls12381G2Affine => Ty::BytesN(192),
            Bls12381Fp => Ty::BytesN(48),
            Bn254G1Affine => Ty::BytesN(64),
            Bn254G2Affine => Ty::BytesN(128),
            Bn254Fp => Ty::BytesN(32),
            Bls12381Fr | Bn254Fr => Ty::U256,
        }
    }
}
