//! SDK services call the protocol's host functions. The signature APIs
//! distinguish a hash produced in this function from arbitrary input bytes.
use super::*;
use calls::host_expr;

impl Scope<'_> {
    pub(super) fn is_digest(&self, v: &Expr) -> bool {
        match v.code.last() {
            Some(Step::Call(Call {
                op: Op::Host(id), ..
            })) => matches!(
                id.as_str(),
                "compute_hash_sha256" | "compute_hash_keccak256"
            ),
            Some(Step::Get(index)) => self.digests.contains(index),
            _ => false,
        }
    }

    pub(super) fn crypto(&mut self, service: &str, id: &str, args: Args) -> Res<Expr> {
        use Ty::*;
        let (host, types, ret) = match (service, id) {
            ("crypto", "sha256") => ("compute_hash_sha256", vec![Bytes], BytesN(32)),
            ("crypto", "keccak256") => ("compute_hash_keccak256", vec![Bytes], BytesN(32)),
            ("crypto", "ed25519_verify") => (
                "verify_sig_ed25519",
                vec![BytesN(32), Bytes, BytesN(64)],
                Void,
            ),
            ("crypto", "secp256r1_verify") => (
                "verify_sig_ecdsa_secp256r1",
                vec![BytesN(65), BytesN(32), BytesN(64)],
                Void,
            ),
            ("crypto", "secp256k1_recover") => (
                "recover_key_ecdsa_secp256k1",
                vec![BytesN(32), BytesN(64), U32],
                BytesN(65),
            ),
            ("crypto", "ml_dsa_44_verify") => (
                "verify_sig_ml_dsa_44",
                vec![BytesN(1312), Bytes, BytesN(2420), Bytes],
                Void,
            ),
            ("crypto", "ml_dsa_65_verify") => (
                "verify_sig_ml_dsa_65",
                vec![BytesN(1952), Bytes, BytesN(3309), Bytes],
                Void,
            ),
            ("crypto", "ml_dsa_87_verify") => (
                "verify_sig_ml_dsa_87",
                vec![BytesN(2592), Bytes, BytesN(4627), Bytes],
                Void,
            ),
            ("bn254" | "bls12_381", _) => return self.curve_service(service, id, args),
            _ => return Err(format!("unsupported {service} method {id}")),
        };
        let inputs = self.many(id, &args, &types)?;
        let digest = match id {
            "secp256r1_verify" => Some(&inputs[1]),
            "secp256k1_recover" => Some(&inputs[0]),
            _ => None,
        };
        if digest.is_some_and(|v| !self.is_digest(v)) {
            return Err(format!(
                "{id} expects a digest from sha256 or keccak256, directly or in an immutable local"
            ));
        }
        Ok(host_expr(host, inputs, ret))
    }
}
