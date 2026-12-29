//! Fixed Soroban wire representations of SDK crypto wrappers. Two wrappers
//! with the same byte width are still different source types.
use super::Ty;

// Soroban SDK 30.1.0, crypto/{bls12_381,bn254}.rs. These public constants
// define which field encodings each SDK constructor accepts.
pub(super) const BLS_FP: [u8; 48] = [
    0x1a, 0x01, 0x11, 0xea, 0x39, 0x7f, 0xe6, 0x9a, 0x4b, 0x1b, 0xa7, 0xb6, 0x43, 0x4b, 0xac, 0xd7,
    0x64, 0x77, 0x4b, 0x84, 0xf3, 0x85, 0x12, 0xbf, 0x67, 0x30, 0xd2, 0xa0, 0xf6, 0xb0, 0xf6, 0x24,
    0x1e, 0xab, 0xff, 0xfe, 0xb1, 0x53, 0xff, 0xff, 0xb9, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xaa, 0xab,
];
pub(super) const BN_FP: [u8; 32] = [
    0x30, 0x64, 0x4e, 0x72, 0xe1, 0x31, 0xa0, 0x29, 0xb8, 0x50, 0x45, 0xb6, 0x81, 0x81, 0x58, 0x5d,
    0x97, 0x81, 0x6a, 0x91, 0x68, 0x71, 0xca, 0x8d, 0x3c, 0x20, 0x8c, 0x16, 0xd8, 0x7c, 0xfd, 0x47,
];
const BLS_FR: &str =
    "52435875175126190479447740508185965837690552500527637822603658699938581184513";
const BN_FR: &str = "21888242871839275222246405745257275088548364400416034343698204186575808495617";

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

    pub fn scalar_modulus(self) -> Option<&'static str> {
        match self {
            Self::Bls12381Fr => Some(BLS_FR),
            Self::Bn254Fr => Some(BN_FR),
            _ => None,
        }
    }

    // Byte prefix and number of serialized components subject to the
    // SDK's Neg implementation. Each selected component must be canonical.
    pub fn layout(self) -> Option<(usize, usize, &'static [u8])> {
        use Wrapper::*;
        Some(match self {
            Bn254Fp => (0, 1, &BN_FP),
            Bn254G1Affine => (32, 1, &BN_FP),
            Bls12381Fp => (0, 1, &BLS_FP),
            Bls12381Fp2 => (0, 2, &BLS_FP),
            Bls12381G1Affine => (48, 1, &BLS_FP),
            Bls12381G2Affine => (96, 2, &BLS_FP),
            _ => return None,
        })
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
