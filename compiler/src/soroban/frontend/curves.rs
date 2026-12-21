//! Typed adapters to the pinned Soroban host. Points use the SDK's
//! fixed-size byte representation. The host validates them at the operation
//! that consumes them. No curve arithmetic is implemented in the compiler.
use super::*;
use calls::host_expr;
use Wrapper::*;

// Soroban SDK 30.1.0, crypto/{bls12_381,bn254}.rs. These public constants
// define which field encodings each SDK constructor accepts.
const BLS_FP: [u8; 48] = [
    0x1a, 0x01, 0x11, 0xea, 0x39, 0x7f, 0xe6, 0x9a, 0x4b, 0x1b, 0xa7, 0xb6, 0x43, 0x4b, 0xac, 0xd7,
    0x64, 0x77, 0x4b, 0x84, 0xf3, 0x85, 0x12, 0xbf, 0x67, 0x30, 0xd2, 0xa0, 0xf6, 0xb0, 0xf6, 0x24,
    0x1e, 0xab, 0xff, 0xfe, 0xb1, 0x53, 0xff, 0xff, 0xb9, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xaa, 0xab,
];
const BN_FP: [u8; 32] = [
    0x30, 0x64, 0x4e, 0x72, 0xe1, 0x31, 0xa0, 0x29, 0xb8, 0x50, 0x45, 0xb6, 0x81, 0x81, 0x58, 0x5d,
    0x97, 0x81, 0x6a, 0x91, 0x68, 0x71, 0xca, 0x8d, 0x3c, 0x20, 0x8c, 0x16, 0xd8, 0x7c, 0xfd, 0x47,
];
const BLS_FR: &str =
    "52435875175126190479447740508185965837690552500527637822603658699938581184513";
const BN_FR: &str = "21888242871839275222246405745257275088548364400416034343698204186575808495617";

fn repr(value: Expr, ty: Ty) -> Expr {
    Expr::call(Op::Representation, vec![value], ty)
}

fn slice(value: &Expr, start: u32, end: u32) -> Expr {
    host_expr(
        "bytes_slice",
        vec![
            value.clone(),
            Expr::literal(Ty::U32, start),
            Expr::literal(Ty::U32, end),
        ],
        Ty::BytesN(end - start),
    )
}

impl Scope<'_> {
    pub(super) fn wrapper(&mut self, kind: Wrapper, method: &str, args: Args) -> Res<Expr> {
        let wire = kind.wire();
        let value = match method {
            "from_array" if wire != Ty::U256 => {
                count(method, args.len(), 2)?;
                self.require_env(Some(args[0]))?;
                self.array_literal("bytesn", args[1], None)?.expect(&wire)?
            }
            "from_bytes" => {
                count(method, args.len(), 1)?;
                if wire == Ty::U256 {
                    let bytes = self.expr(args[0], Some(&Ty::BytesN(32)))?;
                    host_expr("u256_val_from_be_bytes", vec![bytes], Ty::U256)
                } else {
                    self.expr(args[0], Some(&wire))?
                }
            }
            "from_u256" if wire == Ty::U256 => {
                count(method, args.len(), 1)?;
                self.expr(args[0], Some(&wire))?
            }
            _ => return Err(format!("unsupported constructor {kind:?}::{method}")),
        };
        let value = match kind {
            Bls12381Fr | Bn254Fr => {
                // The SDK canonicalizes both scalar constructors on entry.
                let modulus = if kind == Bn254Fr { BN_FR } else { BLS_FR };
                self.arithmetic("%", value, Expr::literal(Ty::U256, modulus))?
            }
            Bls12381Fp | Bls12381Fp2 | Bn254Fp => self.validate_field(kind, value)?,
            _ => value,
        };
        Ok(repr(value, Ty::Curve(kind)))
    }

    fn validate_field(&mut self, kind: Wrapper, value: Expr) -> Res<Expr> {
        let mut code = vec![];
        let value = self.save(value, &mut code);
        let modulus: &[u8] = if kind == Bn254Fp { &BN_FP } else { &BLS_FP };
        let parts = if kind == Bls12381Fp2 {
            vec![slice(&value, 0, 48), slice(&value, 48, 96)]
        } else {
            vec![value.clone()]
        };
        for component in parts {
            let max = Expr::call(Op::Data(modulus.to_vec()), vec![], component.ty.clone());
            let ordering = host_expr("obj_cmp", vec![component, max], Ty::I64);
            let accepted = self.arithmetic("<", ordering, Expr::literal(Ty::I64, 0))?;
            code.extend(Expr::call(Op::Assert, vec![accepted], Ty::Void).code);
            code.push(Step::Drop);
        }
        code.extend(value.code);
        Ok(Expr { ty: value.ty, code })
    }

    pub(super) fn wrapper_method(
        &mut self,
        kind: Wrapper,
        recv: Expr,
        id: &str,
        args: Args,
    ) -> Res<Expr> {
        use Ty::{Bool, BytesN, Curve, U256};
        let wire = kind.wire();
        let scalar = wire == U256;
        match (kind, id, args.as_slice()) {
            (_, "as_val" | "to_val" | "into_val", []) => repr(recv, wire).expect(&Ty::Val),
            (_, "as_u256" | "to_u256", []) if scalar => Ok(repr(recv, U256)),
            (_, "to_bytes", []) if scalar => {
                Ok(host_expr("u256_val_to_be_bytes", vec![recv], BytesN(32)))
            }
            (_, "as_bytes" | "to_bytes" | "into_bytes" | "to_array", []) if !scalar => {
                Ok(repr(recv, wire))
            }
            (Bls12381Fp, "map_to_g1", []) => Ok(host_expr(
                "bls12_381_map_fp_to_g1",
                vec![recv],
                Curve(Bls12381G1Affine),
            )),
            (Bls12381Fp2, "map_to_g2", []) => Ok(host_expr(
                "bls12_381_map_fp2_to_g2",
                vec![recv],
                Curve(Bls12381G2Affine),
            )),
            (Bls12381G1Affine | Bls12381G2Affine, "is_in_subgroup", []) => {
                let group = if kind == Bls12381G1Affine { "g1" } else { "g2" };
                Ok(host_expr(
                    &format!("bls12_381_check_{group}_is_in_subgroup"),
                    vec![recv],
                    Bool,
                ))
            }
            (Bls12381G1Affine | Bls12381G2Affine, "checked_add", [other]) => {
                let other = self.expr(other, Some(&Curve(kind)))?;
                Ok(self.checked_group_sum(kind, vec![recv, other]))
            }
            (_, "pow", [n]) if scalar => {
                let power = self.expr(n, Some(&Ty::U64))?;
                Ok(host_expr(
                    &format!("{}_fr_pow", kind.service()),
                    vec![recv, power],
                    Curve(kind),
                ))
            }
            (_, "inv", []) if scalar => Ok(host_expr(
                &format!("{}_fr_inv", kind.service()),
                vec![recv],
                Curve(kind),
            )),
            _ => Err(format!("unsupported {kind:?} method {id}")),
        }
    }

    fn checked_group_sum(&mut self, kind: Wrapper, args: Vec<Expr>) -> Expr {
        let group = if kind == Bls12381G1Affine { "g1" } else { "g2" };
        let ty = Ty::Curve(kind);
        let ret = Ty::Option(Box::new(ty.clone()));
        let sum = host_expr(&format!("bls12_381_{group}_add"), args, ty);
        let mut code = vec![];
        let point = self.save(sum, &mut code);
        let valid = host_expr(
            &format!("bls12_381_check_{group}_is_in_subgroup"),
            vec![point.clone()],
            Ty::Bool,
        );
        let present = Expr::call(Op::Wrap, vec![point], ret.clone());
        let missing = Expr::literal(ret.clone(), 0);
        code.extend(valid.code);
        code.push(Step::If(present.code, missing.code));
        Expr { ty: ret, code }
    }

    pub(super) fn curve_service(&mut self, service: &str, id: &str, args: Args) -> Res<Expr> {
        use Ty::{Bool, Bytes, Curve, U64};
        let bls = service == "bls12_381";
        let (g1, g2, fr) = if bls {
            (
                Curve(Bls12381G1Affine),
                Curve(Bls12381G2Affine),
                Curve(Bls12381Fr),
            )
        } else {
            (Curve(Bn254G1Affine), Curve(Bn254G2Affine), Curve(Bn254Fr))
        };
        let list = |ty: Ty| Ty::Vec(Box::new(ty));
        let (method, types, ret) = match id {
            "g1_is_on_curve" => (id, vec![g1], Bool),
            "g2_is_on_curve" if bls => (id, vec![g2], Bool),
            "g1_is_in_subgroup" if bls => ("check_g1_is_in_subgroup", vec![g1], Bool),
            "g2_is_in_subgroup" if bls => ("check_g2_is_in_subgroup", vec![g2], Bool),
            "g1_add" => (id, vec![g1.clone(), g1.clone()], g1),
            "g2_add" if bls => (id, vec![g2.clone(), g2.clone()], g2),
            "g1_checked_add" | "g2_checked_add" if bls => {
                let kind = if id == "g1_checked_add" {
                    Bls12381G1Affine
                } else {
                    Bls12381G2Affine
                };
                let v = self.many(id, &args, &[Curve(kind), Curve(kind)])?;
                return Ok(self.checked_group_sum(kind, v));
            }
            "g1_mul" => (id, vec![g1.clone(), fr], g1),
            "g2_mul" if bls => (id, vec![g2.clone(), fr], g2),
            "g1_msm" => (id, vec![list(g1.clone()), list(fr)], g1),
            "g2_msm" if bls => (id, vec![list(g2.clone()), list(fr)], g2),
            "pairing_check" => ("multi_pairing_check", vec![list(g1), list(g2)], Bool),
            "map_fp_to_g1" if bls => (id, vec![Curve(Bls12381Fp)], g1),
            "map_fp2_to_g2" if bls => (id, vec![Curve(Bls12381Fp2)], g2),
            "hash_to_g1" if bls => (id, vec![Bytes, Bytes], g1),
            "hash_to_g2" if bls => (id, vec![Bytes, Bytes], g2),
            "fr_add" | "fr_sub" | "fr_mul" => (id, vec![fr.clone(), fr.clone()], fr),
            "fr_pow" => (id, vec![fr.clone(), U64], fr),
            "fr_inv" => (id, vec![fr.clone()], fr),
            _ => return Err(format!("unsupported {service} method {id}")),
        };
        let inputs = self.many(id, &args, &types)?;
        Ok(host_expr(&format!("{service}_{method}"), inputs, ret))
    }
}
