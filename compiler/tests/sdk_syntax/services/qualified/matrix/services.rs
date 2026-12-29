//! Only public host wrappers are called, with typed guest inputs.
//! These codegen checks do not execute or model their cryptography.
use super::Probe;

pub(super) fn opaque(owner: &str, method: &str) -> Probe {
    match (owner, method) {
        ("Crypto", "sha256" | "keccak256") => Probe::args("message:Bytes", "&message"),
        ("Crypto", "bn254" | "bls12_381") => Probe::default().then(".env().ledger().sequence()"),
        ("Crypto", "ed25519_verify") => Probe::args(
            "key:BytesN<32>,message:Bytes,sig:BytesN<64>",
            "&key,&message,&sig",
        ),
        ("Crypto", "secp256k1_recover") => Probe::args(
            "message:Bytes,sig:BytesN<64>,id:u32",
            "&e.crypto().sha256(&message),&sig,id",
        ),
        ("CryptoHazmat", "secp256k1_recover") => {
            Probe::args("digest:BytesN<32>,sig:BytesN<64>,id:u32", "&digest,&sig,id")
        }
        ("Crypto", "secp256r1_verify") => Probe::args(
            "key:BytesN<65>,message:Bytes,sig:BytesN<64>",
            "&key,&e.crypto().sha256(&message),&sig",
        ),
        ("CryptoHazmat", "secp256r1_verify") => Probe::args(
            "key:BytesN<65>,digest:BytesN<32>,sig:BytesN<64>",
            "&key,&digest,&sig",
        ),
        ("Crypto", "ml_dsa_44_verify" | "ml_dsa_65_verify" | "ml_dsa_87_verify") => {
            let parameters = match method {
                "ml_dsa_44_verify" => {
                    "key:BytesN<1312>,message:Bytes,sig:BytesN<2420>,context:Bytes"
                }
                "ml_dsa_65_verify" => {
                    "key:BytesN<1952>,message:Bytes,sig:BytesN<3309>,context:Bytes"
                }
                _ => "key:BytesN<2592>,message:Bytes,sig:BytesN<4627>,context:Bytes",
            };
            Probe::args(parameters, "&key,&message,&sig,&context")
        }
        ("CryptoHazmat", "poseidon_permutation" | "poseidon2_permutation") => {
            let parameters = if method == "poseidon_permutation" {
                "input:Vec<U256>,field:Symbol,t:u32,d:u32,f:u32,p:u32,coeff:Vec<Vec<U256>>,rounds:Vec<Vec<U256>>"
            } else {
                "input:Vec<U256>,field:Symbol,t:u32,d:u32,f:u32,p:u32,coeff:Vec<U256>,rounds:Vec<Vec<U256>>"
            };
            Probe::args(parameters, "&input,field,t,d,f,p,&coeff,&rounds")
        }
        ("Bls12_381" | "Bn254", _) => groups(owner, method),
        _ => panic!("missing {owner}::{method}"),
    }
}

fn groups(owner: &str, method: &str) -> Probe {
    let family = if owner == "Bls12_381" {
        "Bls12381"
    } else {
        "Bn254"
    };
    let (inputs, args) = match method {
        "g1_add" | "g1_checked_add" => ("a:FamilyG1Affine,b:FamilyG1Affine", "&a,&b"),
        "g2_add" | "g2_checked_add" => ("a:FamilyG2Affine,b:FamilyG2Affine", "&a,&b"),
        "g1_mul" => ("p:FamilyG1Affine,k:FamilyFr", "&p,&k"),
        "g2_mul" => ("p:FamilyG2Affine,k:FamilyFr", "&p,&k"),
        "g1_msm" => ("ps:Vec<FamilyG1Affine>,ks:Vec<FamilyFr>", "ps,ks"),
        "g2_msm" => ("ps:Vec<FamilyG2Affine>,ks:Vec<FamilyFr>", "ps,ks"),
        "g1_is_on_curve" | "g1_is_in_subgroup" => ("p:FamilyG1Affine", "&p"),
        "g2_is_on_curve" | "g2_is_in_subgroup" => ("p:FamilyG2Affine", "&p"),
        "pairing_check" => ("xs:Vec<FamilyG1Affine>,ys:Vec<FamilyG2Affine>", "xs,ys"),
        "map_fp_to_g1" => ("fp:FamilyFp", "&fp"),
        "map_fp2_to_g2" => ("fp:FamilyFp2", "&fp"),
        "hash_to_g1" | "hash_to_g2" => ("message:Bytes,dst:Bytes", "&message,&dst"),
        "fr_add" | "fr_sub" | "fr_mul" => ("a:FamilyFr,b:FamilyFr", "&a,&b"),
        "fr_inv" => ("a:FamilyFr", "&a"),
        "fr_pow" => ("a:FamilyFr,k:u64", "&a,k"),
        _ => panic!("missing {owner}::{method}"),
    };
    Probe::args(inputs.replace("Family", family), args)
}
