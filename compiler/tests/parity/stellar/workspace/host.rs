//! An SDK project with two path dependencies and an imported contract.
//! Both Wasm pairs execute the published lifecycle inputs with the ordinary
//! host budget. The verifier remains an opaque, separately deployed contract.
use soroban_sdk::{
    contractclient, contracterror, symbol_short,
    testutils::{Address as _, AuthorizedFunction, AuthorizedInvocation, EnvTestConfig, Events},
    token,
    xdr::{ContractEventBody, Int128Parts, ScAddress, ScErrorCode, ScErrorType, ScVal},
    Address, Bytes, BytesN, Env, Error, IntoVal, InvokeError, String, Symbol, Val, Vec,
};
use std::{fs, path::PathBuf};

// Use the executable amount, irrespective of the denomination in the comments.
const AMOUNT: i128 = 1_000_000_000;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum PoolError {
    NullifierUsed = 1,
    InsufficientBalance = 2,
    CoinOwnershipProofFailed = 3,
    OnlyAdmin = 4,
    TreeAtCapacity = 5,
    AssociationRootMismatch = 6,
}

#[contractclient(name = "PoolClient")]
pub trait Pool {
    fn get_admin(env: Env) -> Address;
    fn get_balance(env: Env) -> i128;
    fn get_commitments(env: Env) -> Vec<BytesN<32>>;
    fn get_commitment_count(env: Env) -> u32;
    fn get_merkle_depth(env: Env) -> u32;
    fn get_merkle_root(env: Env) -> BytesN<32>;
    fn get_nullifiers(env: Env) -> Vec<BytesN<32>>;
    fn get_association_root(env: Env) -> BytesN<32>;
    fn has_association_set(env: Env) -> bool;
    fn set_association_root(env: Env, caller: Address, root: BytesN<32>) -> Vec<String>;
    fn deposit(env: Env, from: Address, commitment: BytesN<32>) -> Result<u32, PoolError>;
    fn withdraw(env: Env, to: Address, proof: Bytes, signals: Bytes) -> Vec<String>;
}

fn artifacts() -> PathBuf {
    PathBuf::from(std::env::var_os("RATTLE_WORKSPACE_ARTIFACTS").unwrap())
}

fn fixture(e: &Env, name: &str) -> Bytes {
    let bytes = fs::read(artifacts().join(format!("fixtures/{name}.bin"))).unwrap();
    Bytes::from_slice(e, &bytes)
}

fn setup(prefix: &str) -> (Env, Address, Address, Address) {
    let bytes = |id: &str| fs::read(artifacts().join(format!("{prefix}{id}.wasm"))).unwrap();
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let e = &env;
    let admin = Address::generate(e);
    let token = e
        .register_stellar_asset_contract_v2(admin.clone())
        .address();
    let verifier = e.register(bytes("bls12_381_verifier").as_slice(), ());
    let id = e.register(
        bytes("privacy_pools").as_slice(),
        (fixture(e, "key"), &token, &admin, &verifier),
    );
    (env, admin, token, id)
}

fn invocation(id: &Address, name: &str, args: Vec<Val>) -> AuthorizedInvocation {
    AuthorizedInvocation {
        function: AuthorizedFunction::Contract((id.clone(), Symbol::new(id.env(), name), args)),
        sub_invocations: std::vec![],
    }
}

fn transfer(e: &Env, token: &Address, from: &Address, to: &Address) {
    let events = e.events().all().filter_by_contract(token);
    let [event] = events.events() else {
        panic!("expected exactly one asset transfer");
    };
    let ContractEventBody::V0(body) = &event.body;
    assert_eq!(body.topics.len(), 4);
    assert_eq!(
        body.topics[0],
        ScVal::Symbol("transfer".try_into().unwrap())
    );
    assert_eq!(body.topics[1], ScVal::Address(ScAddress::from(from)));
    assert_eq!(body.topics[2], ScVal::Address(ScAddress::from(to)));
    assert_eq!(
        body.data,
        ScVal::I128(Int128Parts {
            hi: 0,
            lo: AMOUNT as u64
        })
    );
}

fn check(prefix: &str) {
    let (env, admin, token, id) = setup(prefix);
    let e = &env;
    let user = Address::generate(e);
    let recipient = Address::generate(e);
    let pool = PoolClient::new(e, &id);
    let bank = token::Client::new(e, &token);
    let issuer = token::StellarAssetClient::new(e, &token);
    let root = BytesN::from_array(e, &[9; 32]);
    let leaf: BytesN<32> = fixture(e, "leaf").try_into().unwrap();
    let proof = fixture(e, "proof");
    let signals = fixture(e, "signals");
    let rejected = fixture(e, "rejected");
    // Four fixed-width public values follow the u32 count.
    let nullifier: BytesN<32> = signals.slice(4..36).try_into().unwrap();
    let tree: BytesN<32> = signals.slice(68..100).try_into().unwrap();
    let association: BytesN<32> = signals.slice(100..132).try_into().unwrap();
    let zero = BytesN::from_array(e, &[0; 32]);
    let aborted = Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction);
    assert_eq!(pool.get_admin(), admin);
    assert_eq!(pool.get_balance(), 0);
    assert_eq!(pool.get_merkle_depth(), 20);
    assert_eq!(pool.get_commitment_count(), 0);
    assert!(pool.get_commitments().is_empty());
    assert!(pool.get_nullifiers().is_empty());
    assert!(!pool.has_association_set());
    assert_eq!(pool.get_association_root(), zero);
    let empty = pool.get_merkle_root();

    // The first call has no credentials. No policy state may change.
    assert_eq!(
        pool.try_set_association_root(&admin, &root),
        Err(Ok(aborted))
    );
    assert!(!pool.has_association_set());
    e.mock_all_auths();
    assert_eq!(
        pool.try_withdraw(&recipient, &proof, &signals),
        Err(Ok(aborted))
    );
    assert!(pool.get_nullifiers().is_empty());
    let message = |s: &str| soroban_sdk::vec![e, String::from_str(e, s)];
    assert_eq!(
        pool.set_association_root(&user, &root),
        message("Only the admin can set association root")
    );
    assert_eq!(e.auths()[0].0, user);
    assert!(!pool.has_association_set());
    assert_eq!(
        pool.set_association_root(&admin, &root),
        message("Association root set successfully")
    );
    assert_eq!(e.auths()[0].0, admin);
    assert!(pool.has_association_set());
    assert_eq!(pool.get_association_root(), root);
    assert_eq!(
        pool.withdraw(&user, &Bytes::new(e), &Bytes::new(e)),
        message("Insufficient balance")
    );
    assert_eq!(e.auths()[0].0, user);

    // The asset contract's balance error (10) is outside the pool's
    // declared error enum. The generated client must keep the original code.
    assert_eq!(
        pool.try_deposit(&user, &leaf),
        Err(Err(InvokeError::Contract(10)))
    );
    assert!(e.events().all().events().is_empty());
    assert_eq!(pool.get_merkle_root(), empty);
    assert_eq!(pool.get_commitment_count(), 0);
    assert_eq!(pool.get_balance(), 0);
    issuer.mint(&user, &AMOUNT);
    assert_eq!(pool.try_deposit(&user, &leaf), Ok(Ok(0)));
    let mut deposit = invocation(&id, "deposit", (&user, &leaf).into_val(e));
    deposit.sub_invocations.push(invocation(
        &token,
        "transfer",
        (&user, &id, AMOUNT).into_val(e),
    ));
    assert_eq!(e.auths(), std::vec![(user.clone(), deposit)]);
    transfer(e, &token, &user, &id);
    assert_eq!(bank.balance(&user), 0);
    assert_eq!(bank.balance(&id), AMOUNT);
    assert_eq!(pool.get_balance(), AMOUNT);
    assert_eq!(pool.get_commitment_count(), 1);
    assert_eq!(pool.get_commitments(), soroban_sdk::vec![e, leaf]);
    assert_ne!(tree, empty);
    assert_eq!(pool.get_merkle_root(), tree);
    assert!(pool.get_nullifiers().is_empty());

    let unchanged = || {
        assert!(e.events().all().events().is_empty());
        assert_eq!(pool.get_merkle_root(), tree);
        assert!(pool.get_nullifiers().is_empty());
        assert_eq!(bank.balance(&id), AMOUNT);
        assert_eq!(bank.balance(&recipient), 0);
    };
    assert_eq!(
        pool.withdraw(&recipient, &proof, &signals),
        message("Association set root mismatch")
    );
    unchanged();
    assert_eq!(
        pool.set_association_root(&admin, &association),
        message("Association root set successfully")
    );
    assert_eq!(
        pool.withdraw(&recipient, &proof, &rejected),
        message("Couldn't verify coin ownership proof")
    );
    unchanged();

    // These literal upstream inputs exercise the real verifier client.
    assert!(pool.withdraw(&recipient, &proof, &signals).is_empty());
    let withdraw = invocation(&id, "withdraw", (&recipient, &proof, &signals).into_val(e));
    assert_eq!(e.auths(), std::vec![(recipient.clone(), withdraw)]);
    transfer(e, &token, &id, &recipient);
    assert_eq!(bank.balance(&recipient), AMOUNT);
    assert_eq!(bank.balance(&id), 0);
    let spent = soroban_sdk::vec![e, nullifier];
    assert_eq!(pool.get_nullifiers(), spent);
    assert_eq!(pool.get_merkle_root(), tree);

    // The balance check takes precedence. Fund the same pool again to
    // observe duplicate rejection without changing the commitment tree.
    assert_eq!(
        pool.withdraw(&recipient, &proof, &signals),
        message("Insufficient balance")
    );
    issuer.mint(&id, &AMOUNT);
    assert_eq!(
        pool.withdraw(&recipient, &proof, &signals),
        message("Nullifier already used")
    );
    assert!(e.events().all().events().is_empty());
    assert_eq!(pool.get_nullifiers(), spent);
    assert_eq!(bank.balance(&recipient), AMOUNT);
    assert_eq!(bank.balance(&id), AMOUNT);
    assert_eq!(pool.get_merkle_root(), tree);
}

#[test]
fn the_reference_and_cli_workspace_guests_observe_the_same_lifecycle() {
    for prefix in ["", "sdk_"] {
        check(prefix);
    }
}

#[test]
fn controlled_full_tree_rolls_back_the_prior_transfer_on_typed_error() {
    for prefix in ["", "sdk_"] {
        let (env, _, token, id) = setup(prefix);
        let e = &env;
        let user = Address::generate(e);
        let pool = PoolClient::new(e, &id);
        let bank = token::Client::new(e, &token);
        let leaf: BytesN<32> = fixture(e, "leaf").try_into().unwrap();
        let leaves = soroban_sdk::vec![e, leaf.clone()];
        // Controlled ledger state only. Depth zero accommodates one entry.
        // The ordinary constructor always uses depth 20.
        e.as_contract(&id, || {
            let state = e.storage().instance();
            state.set(&symbol_short!("depth"), &0u32);
            state.set(&symbol_short!("leaves"), &leaves);
            state.set(&symbol_short!("root"), &leaf);
        });
        e.mock_all_auths();
        token::StellarAssetClient::new(e, &token).mint(&user, &AMOUNT);
        assert_eq!(pool.get_merkle_depth(), 0);
        assert_eq!(pool.get_commitments(), leaves);
        assert_eq!(bank.balance(&user), AMOUNT);
        assert_eq!(bank.balance(&id), 0);
        assert_eq!(
            pool.try_deposit(&user, &leaf),
            Err(Ok(PoolError::TreeAtCapacity))
        );
        assert!(e.events().all().events().is_empty());
        assert_eq!(bank.balance(&user), AMOUNT);
        assert_eq!(bank.balance(&id), 0);
        assert_eq!(pool.get_merkle_depth(), 0);
        assert_eq!(pool.get_commitments(), leaves);
        assert_eq!(pool.get_merkle_root(), leaf);
        assert!(pool.get_nullifiers().is_empty());
    }
}
