//! The host dispatches __check_auth. Exercise it by signing an invocation
//! of the upstream per-user counter with a deterministic test key.
use super::{artifacts, deploy, Pair};
use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    xdr::{
        Hash, HashIdPreimage, HashIdPreimageSorobanAuthorizationWithAddress, InvokeContractArgs,
        Limits, ScAddress, ScVal, SorobanAddressCredentials, SorobanAuthorizationEntry,
        SorobanAuthorizedFunction, SorobanAuthorizedInvocation, SorobanCredentials, WriteXdr,
    },
    Address, Bytes, BytesN, Env, Error,
};

struct Account {
    p: Pair,
    counter: Address,
    peer: Address,
    approval: SorobanAuthorizationEntry,
}

impl Account {
    fn new() -> Self {
        let key = SigningKey::from_bytes(&[19; 32]);
        let (p, ()) = deploy("simple_account", |g, wasm| {
            let owner = BytesN::from_array(&g.env, key.verifying_key().as_bytes());
            g.register(&g.address.clone(), wasm, (owner,));
        });
        Self::signed(p, |e, digest| {
            BytesN::from_array(e, &key.sign(digest).to_bytes()).into()
        })
    }

    fn signed(mut p: Pair, sign: impl FnOnce(&Env, &[u8; 32]) -> ScVal) -> Self {
        let counter = std::fs::read(artifacts().join("rust/reference_auth.wasm")).unwrap();
        let e = p.env();
        let peer = p.rattle.env.register(counter.as_slice(), ());
        let counter = e.register(counter.as_slice(), ());
        assert_eq!(ScAddress::from(&counter), ScAddress::from(&peer));
        let address = ScAddress::from(&p.rust.address);
        let invocation = SorobanAuthorizedInvocation {
            function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                contract_address: ScAddress::from(&counter),
                function_name: "increment".try_into().unwrap(),
                args: vec![ScVal::Address(address.clone()), ScVal::U32(7)]
                    .try_into()
                    .unwrap(),
            }),
            sub_invocations: Default::default(),
        };
        let request = HashIdPreimageSorobanAuthorizationWithAddress {
            network_id: Hash(e.ledger().network_id().to_array()),
            address,
            nonce: 101,
            signature_expiration_ledger: 150,
            invocation,
        };
        let message = HashIdPreimage::SorobanAuthorizationWithAddress(request.clone())
            .to_xdr(Limits::none())
            .unwrap();
        let digest = e.crypto().sha256(&Bytes::from_slice(e, &message));
        let signature = sign(e, &digest.to_array());
        let approval = SorobanAuthorizationEntry {
            root_invocation: request.invocation,
            credentials: SorobanCredentials::AddressV2(SorobanAddressCredentials {
                address: request.address,
                nonce: request.nonce,
                signature_expiration_ledger: request.signature_expiration_ledger,
                signature,
            }),
        };
        let (counter, peer) = p.begin_authorization(counter, peer);
        Self {
            p,
            counter,
            peer,
            approval,
        }
    }

    fn increment(&self, n: u32) -> Result<ScVal, Error> {
        let args = [
            ScVal::Address(ScAddress::from(&self.p.rust.address)),
            ScVal::U32(n),
        ];
        self.p.check_auth(
            &self.counter,
            &self.peer,
            "increment",
            &args,
            &self.approval,
        )
    }
}

#[test]
fn a_signature_for_the_counter_dispatches_the_account_callback() {
    let account = Account::new();
    assert_eq!(account.increment(7), Ok(ScVal::U32(7)));
}

#[test]
fn an_approval_is_valid_for_only_the_signed_amount() {
    let account = Account::new();
    assert!(account.increment(8).is_err());
    assert_eq!(account.increment(7), Ok(ScVal::U32(7)));
}

#[test]
fn a_second_invocation_with_the_consumed_nonce_fails() {
    let account = Account::new();
    assert_eq!(account.increment(7), Ok(ScVal::U32(7)));
    assert!(account.increment(7).is_err());
}

#[test]
fn a_registered_delegate_can_approve_one_counter_increment() {
    use super::super::account::delegation;
    use soroban_sdk::{vec as sdk_vec, TryFromVal};
    let delegate = super::super::account::delegate_code();
    let counter = std::fs::read(artifacts().join("rust/reference_auth.wasm")).unwrap();
    for registered in [false, true] {
        let (mut p, delegate_id) = deploy("modular_account", |g, wasm| {
            let signer = delegation::delegate(&g.env, &delegate);
            let signers = if registered {
                sdk_vec![&g.env, signer.clone()]
            } else {
                soroban_sdk::Vec::<Address>::new(&g.env)
            };
            g.register(&g.address.clone(), wasm, (signers,));
            ScAddress::from(&signer)
        });
        let target = p.env().register(counter.as_slice(), ());
        let peer = p.rattle.env.register(counter.as_slice(), ());
        assert_eq!(ScAddress::from(&target), ScAddress::from(&peer));
        let args = vec![
            ScVal::Address(ScAddress::from(&p.rust.address)),
            ScVal::U32(17),
        ];
        let call = SorobanAuthorizedInvocation {
            function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                contract_address: ScAddress::from(&target),
                function_name: "increment".try_into().unwrap(),
                args: args.clone().try_into().unwrap(),
            }),
            sub_invocations: Default::default(),
        };
        let id = Address::try_from_val(p.env(), &delegate_id).unwrap();
        let approval = delegation::signed(p.env(), &p.rust.address, &id, call, 150);
        let (target, peer) = p.begin_authorization(target, peer);
        let invoke = || p.check_auth(&target, &peer, "increment", &args, &approval);
        if registered {
            assert_eq!(invoke(), Ok(ScVal::U32(17)));
        }
        assert!(invoke().is_err());
    }
}

fn ed_signature(e: &Env, key: &SigningKey, digest: &[u8; 32]) -> ScVal {
    use soroban_sdk::{IntoVal, Map, Symbol, Val};
    let mut record: Map<Symbol, Val> = Map::new(e);
    record.set(
        Symbol::new(e, "public_key"),
        BytesN::from_array(e, key.verifying_key().as_bytes()).into_val(e),
    );
    record.set(
        Symbol::new(e, "signature"),
        BytesN::from_array(e, &key.sign(digest).to_bytes()).into_val(e),
    );
    record.into()
}

#[test]
fn one_of_the_registered_keys_is_sufficient_for_the_multisig_account() {
    let keys = [11u8, 37, 42].map(|b| SigningKey::from_bytes(&[b; 32]));
    for (i, key) in keys.iter().enumerate() {
        let (p, ()) = deploy("multisig_1_of_n_account_contract", |g, wasm| {
            let owners = soroban_sdk::Vec::from_array(
                &g.env,
                [0, 1]
                    .map(|n: usize| BytesN::from_array(&g.env, keys[n].verifying_key().as_bytes())),
            );
            g.register(&g.address.clone(), wasm, (owners,));
        });
        let a = Account::signed(p, |e, msg| ed_signature(e, key, msg));
        if i < 2 {
            assert_eq!(a.increment(7), Ok(ScVal::U32(7)));
        }
        assert!(a.increment(7).is_err());
    }
}

#[test]
fn ml_dsa_account_binds_the_payload_to_the_domain() {
    let key = ml_dsa::SigningKey::<ml_dsa::MlDsa65>::from_seed(&[7; 32].into());
    let public: [u8; 1952] = key.expanded_key().verifying_key().encode().into();
    for domain in [b"wrong".as_slice(), b""] {
        let (p, ()) = deploy("ml_dsa_account", |g, wasm| {
            let owner = BytesN::from_array(&g.env, &public);
            g.register(&g.address.clone(), wasm, (owner,));
        });
        let a = Account::signed(p, |e, msg| {
            let encoded: [u8; 3309] = key
                .expanded_key()
                .sign_deterministic(msg, domain)
                .unwrap()
                .encode()
                .into();
            BytesN::from_array(e, &encoded).into()
        });
        if domain.is_empty() {
            assert_eq!(a.increment(7), Ok(ScVal::U32(7)));
        }
        assert!(a.increment(7).is_err());
    }
}

#[test]
fn the_bls_example_uses_the_same_domain_and_encoded_points_as_the_sdk() {
    use soroban_sdk::{
        bytesn,
        crypto::bls12_381::{Bls12381Fr, Bls12381G1Affine},
        U256,
    };
    const DOMAIN: &[u8] = b"BLSSIG-V01-CS01-with-BLS12381G2_XMD:SHA-256_SSWU_RO_";
    // The example contains the negative generator. Use the SDK for all
    // operations, with a deterministic aggregate key in this test only.
    let scalar = |e: &Env| Bls12381Fr::from_u256(U256::from_u32(e, 17));
    let (p, ()) = deploy("bls_signature", |g, wasm| {
        let e = &g.env;
        let negative=bytesn!(e,0x17f1d3a73197d7942695638c4fa9ac0fc3688c4f9774b905a14e3a3f171bac586c55e83ff97a1aeffb3af00adb22c6bb114d1d6855d545a8aa7d76c8cf2e21f267816aef1db507c96655b9d5caac42364e6f38ba0ecb751bad54dcd6b939c2ca);
        let public = (-Bls12381G1Affine::from_bytes(negative) * scalar(e)).to_bytes();
        g.register(&g.address.clone(), wasm, (public,));
    });
    p.rejects("increment", ());
    let a = Account::signed(p, |e, msg| {
        let point = e
            .crypto()
            .bls12_381()
            .hash_to_g2(&Bytes::from_slice(e, msg), &Bytes::from_slice(e, DOMAIN));
        (point * scalar(e)).to_bytes().into()
    });
    assert_eq!(a.increment(7), Ok(ScVal::U32(7)));
    assert!(a.increment(7).is_err());
    super::record_auth(&a.p);
    a.p.returns("increment", (), 1u32);
}

#[test]
fn a_duplicate_owner_counts_once_and_authority_is_required_to_add_limits() {
    use soroban_sdk::testutils::Address as _;
    let keys = [15u8, 27].map(|byte| SigningKey::from_bytes(&[byte; 32]));
    for key in &keys {
        let (p, ()) = deploy("account", |g, wasm| {
            let owner = BytesN::from_array(&g.env, keys[0].verifying_key().as_bytes());
            let signers = soroban_sdk::vec![&g.env, owner.clone(), owner];
            g.register(&g.address.clone(), wasm, (signers,));
        });
        let a = Account::signed(p, |e, msg| {
            ScVal::Vec(Some(vec![ed_signature(e, key, msg)].try_into().unwrap()))
        });
        if key.verifying_key() == keys[0].verifying_key() {
            assert_eq!(a.increment(7), Ok(ScVal::U32(7)));
        }
        assert!(a.increment(7).is_err());
        let token = Address::generate(a.p.env());
        a.p.rejects("add_limit", (&token, 100i128));
        super::record_auth(&a.p);
        a.p.returns("add_limit", (&token, 100i128), ());
    }
}
