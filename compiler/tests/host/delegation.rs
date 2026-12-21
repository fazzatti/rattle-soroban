//! Shared construction of real Soroban delegated credentials for isolated hosts.
use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    contracttype,
    xdr::{
        Hash, HashIdPreimage, HashIdPreimageSorobanAuthorizationWithAddress, Limits, ScAddress,
        ScVal, SorobanAddressCredentials, SorobanAddressCredentialsWithDelegates,
        SorobanAuthorizationEntry, SorobanAuthorizedInvocation, SorobanCredentials,
        SorobanDelegateSignature, WriteXdr,
    },
    Address, Bytes, BytesN, Env,
};

#[contracttype]
pub struct Signatures {
    pub first: BytesN<64>,
    pub second: BytesN<64>,
}

pub fn delegate(e: &Env, code: &[u8]) -> Address {
    let one = SigningKey::from_bytes(&[5; 32]);
    let two = SigningKey::from_bytes(&[7; 32]);
    e.register(
        code,
        (
            BytesN::from_array(e, one.verifying_key().as_bytes()),
            BytesN::from_array(e, two.verifying_key().as_bytes()),
        ),
    )
}

pub fn signed(
    e: &Env,
    account: &Address,
    delegate: &Address,
    root: SorobanAuthorizedInvocation,
    expiration: u32,
) -> SorobanAuthorizationEntry {
    let one = SigningKey::from_bytes(&[5; 32]);
    let two = SigningKey::from_bytes(&[7; 32]);
    let address_credentials = SorobanAddressCredentials {
        address: ScAddress::from(account),
        nonce: 1,
        signature_expiration_ledger: expiration,
        signature: ScVal::Void,
    };
    let payload = HashIdPreimage::SorobanAuthorizationWithAddress(
        HashIdPreimageSorobanAuthorizationWithAddress {
            network_id: Hash(e.ledger().network_id().to_array()),
            address: address_credentials.address.clone(),
            nonce: address_credentials.nonce,
            signature_expiration_ledger: address_credentials.signature_expiration_ledger,
            invocation: root.clone(),
        },
    );
    let digest = e
        .crypto()
        .sha256(&Bytes::from_slice(
            e,
            &payload.to_xdr(Limits::none()).unwrap(),
        ))
        .to_array();
    let sigs = Signatures {
        first: BytesN::from_array(e, &one.sign(&digest).to_bytes()),
        second: BytesN::from_array(e, &two.sign(&digest).to_bytes()),
    };
    let signer = SorobanDelegateSignature {
        address: ScAddress::from(delegate),
        signature: sigs.try_into().unwrap(),
        nested_delegates: Default::default(),
    };
    SorobanAuthorizationEntry {
        root_invocation: root,
        credentials: SorobanCredentials::AddressWithDelegates(
            SorobanAddressCredentialsWithDelegates {
                address_credentials,
                delegates: vec![signer].try_into().unwrap(),
            },
        ),
    }
}
