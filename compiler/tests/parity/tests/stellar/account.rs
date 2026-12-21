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
    Address, Bytes, BytesN, Error,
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
        let counter = std::fs::read(artifacts().join("rust/reference_auth.wasm")).unwrap();
        let (p, ()) = deploy("simple_account", |g, wasm| {
            let owner = BytesN::from_array(&g.env, key.verifying_key().as_bytes());
            g.register(&g.address.clone(), wasm, (owner,));
        });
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
        let signature = BytesN::from_array(e, &key.sign(&digest.to_array()).to_bytes());
        let approval = SorobanAuthorizationEntry {
            root_invocation: request.invocation,
            credentials: SorobanCredentials::AddressV2(SorobanAddressCredentials {
                address: request.address,
                nonce: request.nonce,
                signature_expiration_ledger: request.signature_expiration_ledger,
                signature: signature.into(),
            }),
        };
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
