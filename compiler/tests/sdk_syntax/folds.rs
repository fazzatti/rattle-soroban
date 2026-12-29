use super::super::{model, rejected};

#[test]
fn checked_series_keeps_a_checked_result_in_the_lifted_proof() {
    let src = r#"#[contractimpl]
    impl Test {
        pub fn total(n: u32) -> u32
            requires { n <= 92682 }
            traps_if { n > 92682 }
            ensures { (result as u64) == ((n as u64) * (n as u64) - (n as u64)) / 2u64 }
        {
            let mut value = 0u32;
            for i in 0..n {
                value += i;
            }
            value
        }
    }"#;
    model(src);
    let err = rejected(&src.replace("n > 92682", "n >= 92682"));
    assert!(err.contains("traps_if"), "{err}");
}

#[test]
fn unknown_vector_elements_use_the_same_void_and_boolean_discriminators() {
    let src = r#"#[contractimpl]
    impl Test {
        pub fn tags(v: Vec<Val>) -> bool
            ensures { result }
        {
            let first = v.get_unchecked(0);
            let again = v.get_unchecked(0);
            first.is_void() == again.is_void()
                && first.is_true() == again.is_true()
                && first.is_false() == again.is_false()
        }
    }"#;
    model(src);
    let err = rejected(&src.replace("first.is_true()", "first.is_false()"));
    assert!(err.contains("ensures"), "{err}");
}

// The compiler allocates the two hidden zip temporaries *after* all
// user locals. Keep three locals after the loop, as in the pinned ports.
#[test]
fn the_reviewed_zip_rules_cover_saved_arguments_after_the_loop() {
    let src = r#"
    use soroban_sdk::crypto::bn254::{Bn254Fr, Bn254G1Affine, Bn254G2Affine};
    #[contracttype]
    pub struct Key {
        pub ic: Vec<Bn254G1Affine>,
        pub second: Bn254G2Affine,
    }
    #[contracttype]
    pub struct Header {
        pub first: Bn254G1Affine,
        pub second: Bn254G2Affine,
    }
    #[contracterror]
    #[repr(u32)]
    pub enum Error { Length = 0 }
    #[contractimpl]
    impl Test {
        pub fn verify_proof(
            env:Env, verification_key:Key, header:Header, public_inputs:Vec<Bn254Fr>
        ) -> Result<bool,Error>
            // RULES
        {
            if public_inputs.len()+1 != verification_key.ic.len() {
                return Err(Error::Length);
            }
            let service=env.crypto().bn254();
            let mut saved=verification_key.ic.get(0).unwrap();
            for (input, element) in public_inputs.iter().zip(verification_key.ic.iter().skip(1)) {
                let reply=service.g1_mul(&element,&input);
                saved=service.g1_add(&saved,&reply);
            }
            let first = -header.first;
            let left = soroban_sdk::vec![&env,first,saved];
            let right = soroban_sdk::vec![&env,header.second,verification_key.second];
            Ok(service.pairing_check(left, right))
        }
    }"#;
    for (service, prefix, rules) in [
        (
            "bn254",
            "Bn254",
            include_str!("../parity/stellar/rules/groth16_verifier_contracts_bn254_verifier.rules"),
        ),
        (
            "bls12_381",
            "Bls12381",
            include_str!(
                "../parity/stellar/rules/groth16_verifier_contracts_bls12_381_verifier.rules"
            ),
        ),
    ] {
        let body = src
            .replace("bn254", service)
            .replace("Bn254", prefix)
            .replace("// RULES", rules.strip_prefix("fn verify_proof\n").unwrap());
        model(&body);
        let status = "service.pairing_check(left, right)";
        let rejected = |replacement: &str| {
            let changed = super::super::contract(&body.replace(status, replacement));
            rattle_soroban::compile_unverified(&changed).unwrap();
            rattle_soroban::compile(&changed, true)
                .err()
                .expect("accepted an altered final status")
        };
        let negated = rejected(&format!("!{status}"));
        assert!(negated.contains("loop induction zip_reply"), "{negated}");
        let repeated = rejected(
            "{ let _ = service.pairing_check(left.clone(), right.clone()); service.pairing_check(left, right) }",
        );
        assert!(repeated.contains("zip_reply requires"), "{repeated}");
    }
}

#[test]
fn a_shared_sdk_vector_preserves_the_seed_and_can_fail_in_the_step() {
    let src = r#"#[contractimpl]
    impl Test {
        pub fn digest(e: Env, seed: Bytes, parts: Vec<BytesN<32>>) -> BytesN<32>
            reads {}
            ensures { if parts.len()==0 { result == e.crypto().keccak256(&seed).to_bytes() } else { true } }
        {
            let mut current=e.crypto().keccak256(&seed);
            for part in parts.iter() {
                let prior=current.to_bytes();
                let mut pair:Bytes=prior.into();
                pair.append(&part.into());
                current=e.crypto().keccak256(&pair);
            }
            current.to_bytes()
        }
    }"#;
    model(src);
    let wrong = src.replace("result == ", "result != ");
    assert!(rejected(&wrong).contains("ensures"));
}
