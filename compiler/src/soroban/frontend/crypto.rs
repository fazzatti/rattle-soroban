//! SDK services call the protocol's host functions. The signature APIs
//! distinguish a hash produced in this function from arbitrary input bytes.
use super::*;
use calls::host_expr;

// The source-only Hash -> BytesN marker distinguishes two SDK types until
// all reads, assignments and helper exits have been checked. It is exactly
// one unchanged guest word. Drop only that identity, never a conversion,
// check or a view that changes the carrier. Leave all lexical blocks,
// local slots and the ordering of every effect intact.
fn erase_views(code: &mut Code) {
    code.retain_mut(|step| {
        match step {
            Step::Call(c)
                if c.op == Op::Representation
                    && c.args.as_slice() == [Ty::BytesN(32)]
                    && c.ret == Ty::BytesN(32) =>
            {
                return false
            }
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                erase_views(a);
                erase_views(b);
            }
            Step::Block(body) | Step::Old(body) => erase_views(body),
            _ => {}
        }
        true
    });
}

fn erase_rule_views(rules: &mut [Rule]) {
    for rule in rules {
        erase_views(&mut rule.condition);
        for effect in &mut rule.effects {
            erase_views(&mut effect.when);
            erase_views(&mut effect.args);
        }
        for limit in &mut rule.limits {
            erase_views(limit);
        }
    }
}

pub(super) fn erase_digest_views(
    code: &mut Code,
    rules: &mut [Rule],
    mut iteration: Option<&mut Iteration>,
) {
    erase_views(code);
    erase_rule_views(rules);
    while let Some(plan) = iteration {
        erase_rule_views(&mut plan.rules);
        iteration = plan.next.as_deref_mut();
    }
}

impl Scope<'_> {
    // Hash<32> and BytesN<32> use the same host object. A conditional
    // needs the same guarantee from both branches. A mutable slot is
    // checked on every write before the method can leave the frontend.
    fn digest_tail(&self, code: &[Step]) -> bool {
        match code.last() {
            Some(Step::Call(Call {
                op: Op::Host(id), ..
            })) => matches!(
                id.as_str(),
                "compute_hash_sha256" | "compute_hash_keccak256"
            ),
            Some(Step::Get(index)) => self.digests.contains_key(index),
            Some(Step::If(yes, no)) => self.digest_tail(yes) && self.digest_tail(no),
            _ => false,
        }
    }

    pub(super) fn is_digest(&self, v: &Expr) -> bool {
        v.ty == Ty::BytesN(32) && self.digest_tail(&v.code)
    }

    // Give an explicit Hash -> BytesN conversion a distinct last step.
    // This is an identity on the guest word. It also keeps an inverse
    // array_view from restoring provenance after a round trip via [u8; 32].
    pub(super) fn hash_bytes(value: Expr) -> Expr {
        Expr::call(Op::Representation, vec![value], Ty::BytesN(32))
    }

    pub(super) fn bind_typed_digest(&mut self, local: &syn::Local, code: &mut Code) -> Res<bool> {
        let (syn::Pat::Type(p), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        let (ty, depth) = match p.ty.as_ref() {
            syn::Type::Reference(r) if r.mutability.is_none() => (&*r.elem, 1),
            ty => (ty, 0),
        };
        if !parse::digest_annotation(ty, &self.defs.names) {
            return Ok(false);
        }
        if init.diverge.is_some() || self.reference_depth(&init.expr) != depth {
            return Err("a Hash<32> binding must match the borrow of its initializer".into());
        }
        let value = self.expr(&init.expr, Some(&Ty::BytesN(32)))?;
        if !self.is_digest(&value) {
            return Err("Hash<32> requires a digest from sha256, keccak256 or __check_auth".into());
        }
        self.bind_shared(&p.pat, value, depth, code)?;
        Ok(true)
    }

    // A write's value precedes its Set. Check all writes at method scope,
    // including those made through aliases and in untaken branches. A
    // helper returning Hash must also establish the origin on every exit
    // to its callback block, ignoring jumps confined to nested scopes.
    pub(super) fn checked_digests(&self, code: &[Step], exit: Option<u32>) -> bool {
        code.iter().enumerate().all(|(i, step)| match step {
            Step::Set(slot) if exit.is_none() && self.digests.get(slot) == Some(&false) => {
                self.digest_tail(&code[..i])
            }
            Step::Leave(n) if exit == Some(*n) => self.digest_tail(&code[..i]),
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                self.checked_digests(a, exit) && self.checked_digests(b, exit)
            }
            Step::Block(body) => self.checked_digests(body, exit.map(|n| n + 1)),
            _ => true,
        })
    }

    pub(super) fn digest_result(&mut self, id: &str, result: Expr) -> Res<Expr> {
        if self.is_digest(&result) {
            return Ok(result);
        }
        if let [Step::Block(body)] = result.code.as_slice() {
            if self.checked_digests(body, Some(0))
                && (matches!(body.last(), Some(Step::Leave(0))) || self.digest_tail(body))
            {
                let mut code = vec![];
                let slot = self.locals.len() as u32;
                let word = self.save(result, &mut code);
                self.digests.insert(slot, true);
                return Ok(pattern::append(code, word));
            }
        }
        Err(format!(
            "{id} must return a digest on every path yielding Hash<32>"
        ))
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
            ("crypto" | "crypto_hazmat", "secp256r1_verify") => (
                "verify_sig_ecdsa_secp256r1",
                vec![BytesN(65), BytesN(32), BytesN(64)],
                Void,
            ),
            ("crypto" | "crypto_hazmat", "secp256k1_recover") => (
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
            ("crypto_hazmat", "poseidon_permutation" | "poseidon2_permutation") => {
                let state = Vec(Box::new(U256));
                let matrix = Vec(Box::new(state.clone()));
                let params = if id == "poseidon_permutation" {
                    matrix.clone()
                } else {
                    state.clone()
                };
                (
                    id,
                    vec![state.clone(), Symbol, U32, U32, U32, U32, params, matrix],
                    state,
                )
            }
            ("bn254" | "bls12_381", _) => return self.curve_service(service, id, args),
            _ => return Err(format!("unsupported {service} method {id}")),
        };
        let inputs = self.many(id, &args, &types)?;
        let digest = match id {
            "secp256r1_verify" => Some(&inputs[1]),
            "secp256k1_recover" => Some(&inputs[0]),
            _ => None,
        };
        // Only the explicit raw SDK entry point takes BytesN<32>.
        // The ordinary Crypto service always requires digest provenance.
        if service == "crypto" && digest.is_some_and(|v| !self.is_digest(v)) {
            return Err(format!(
                "{id} expects a digest from sha256, keccak256 or __check_auth"
            ));
        }
        Ok(host_expr(host, inputs, ret))
    }
}
