use super::Pair;
use soroban_sdk::{testutils::Address as _, Address};

#[test]
fn account_configuration_is_write_once() {
    let p = Pair::new("account");
    let delegate = Address::generate(p.env());
    let target = Address::generate(p.env());
    p.returns("setup", (&delegate, &target), ());
    p.rejects("setup", (&target, &delegate));
}

// Both guests receive the same two-signature approval. The host selects
// __check_auth from the account address in the signed credential.
#[path = "../../host/delegation.rs"]
pub(super) mod delegation;
use super::{artifacts, compare_state, metrics};
use soroban_sdk::{
    xdr::{
        InvokeContractArgs, ScAddress, ScVal, SorobanAuthorizationEntry, SorobanAuthorizedFunction,
        SorobanAuthorizedInvocation, SorobanCredentials,
    },
    Error, TryFromVal,
};

// Keep this companion and the outer target entirely in Rust in both
// hosts. The candidate must have no influence on the reference's code.
pub(super) fn delegate_code() -> std::vec::Vec<u8> {
    std::fs::read(artifacts().join("support/support_delegate.wasm")).unwrap()
}

struct Approval {
    pair: Pair,
    target: Address,
    peer: Address,
    entry: SorobanAuthorizationEntry,
    args: std::vec::Vec<ScVal>,
}

impl Approval {
    fn new() -> Self {
        let mut pair = Pair::new("account");
        let guest = delegate_code();
        let delegate = delegation::delegate(pair.env(), &guest);
        let other = delegation::delegate(&pair.rattle.env, &guest);
        assert_eq!(ScAddress::from(&delegate), ScAddress::from(&other));
        let code = std::fs::read(artifacts().join("rust/reference_access.wasm")).unwrap();
        let target = pair.env().register(code.as_slice(), ());
        let peer = pair.rattle.env.register(code.as_slice(), ());
        assert_eq!(ScAddress::from(&target), ScAddress::from(&peer));
        pair.returns("setup", (&delegate, &target), ());
        let args = vec![
            ScVal::Address(ScAddress::from(&pair.rust.address)),
            ScVal::U32(9),
        ];
        let root = SorobanAuthorizedInvocation {
            function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                contract_address: ScAddress::from(&target),
                function_name: "store".try_into().unwrap(),
                args: args.clone().try_into().unwrap(),
            }),
            sub_invocations: Default::default(),
        };
        let entry = delegation::signed(pair.env(), &pair.rust.address, &delegate, root, 150);
        let (target, peer) = pair.begin_authorization(target, peer);
        Self {
            pair,
            target,
            peer,
            entry,
            args,
        }
    }

    fn store(&self) -> Result<ScVal, Error> {
        self.pair
            .check_auth(&self.target, &self.peer, "store", &self.args, &self.entry)
    }
}

impl Pair {
    // Isolate the first signed invocation from setup. Replaying an entry
    // still uses the same hosts, including the consumed nonce.
    pub(super) fn begin_authorization(
        &mut self,
        target: Address,
        peer: Address,
    ) -> (Address, Address) {
        let id = ScAddress::from(&target);
        assert_eq!(id, ScAddress::from(&peer));
        self.reload_ledger();
        (
            Address::try_from_val(self.env(), &id).unwrap(),
            Address::try_from_val(&self.rattle.env, &id).unwrap(),
        )
    }

    pub(super) fn check_auth(
        &self,
        target: &Address,
        peer: &Address,
        method: &str,
        args: &[ScVal],
        entry: &SorobanAuthorizationEntry,
    ) -> Result<ScVal, Error> {
        self.rust.env.set_auths(std::slice::from_ref(entry));
        self.rattle.env.set_auths(std::slice::from_ref(entry));
        let reference_tx = self.rust.simulate(target, method, args, Some(entry));
        let actual_tx = self.rattle.simulate(peer, method, args, Some(entry));
        let reference = self.rust.call_at(target, method, args);
        let actual = self.rattle.call_at(peer, method, args);
        assert_eq!(actual, reference, "account authorization outcome diverged");
        compare_state(self.rattle.state(), self.rust.state());
        // This is the whole transaction that exercises account auth, including
        // the outer contract. A rejected credential can fail before dispatch.
        metrics::record(
            self,
            "__check_auth",
            actual.is_ok(),
            actual_tx,
            reference_tx,
        );
        actual
    }
}

#[test]
fn host_accepts_signature_bound_to_the_account_and_exact_invocation() {
    let a = Approval::new();
    assert_eq!(a.store(), Ok(ScVal::Void));
    assert_eq!(a.pair.env().auths()[0].0, a.pair.rust.address);
}

#[test]
fn approved_credential_cannot_be_replayed() {
    let a = Approval::new();
    assert_eq!(a.store(), Ok(ScVal::Void));
    a.store().unwrap_err();
}

#[test]
fn missing_delegate_cannot_authorize_the_account() {
    let mut a = Approval::new();
    let SorobanCredentials::AddressWithDelegates(ref mut c) = a.entry.credentials else {
        panic!()
    };
    c.delegates = Default::default();
    a.store().unwrap_err();
}

#[test]
fn changing_a_signed_argument_prevents_the_call() {
    let mut a = Approval::new();
    a.args[1] = ScVal::U32(10);
    a.store().unwrap_err();
    // Rejected in the common Rust caller before either account runs.
    // Changing the unused account code must not affect even a single
    // resource or make the rejected path look cheaper.
    let detail = |g: &super::Guest| {
        g.env
            .host()
            .get_detailed_last_invocation_resources()
            .unwrap()
    };
    let reference = detail(&a.pair.rust);
    assert!(reference.sub_call_resources.is_empty());
    assert_eq!(detail(&a.pair.rattle), reference);
    let billed = a.pair.env().cost_estimate().resources();
    assert_eq!(
        (
            billed.persistent_rent_ledger_bytes,
            billed.temporary_rent_ledger_bytes
        ),
        (0, 0)
    );
}

#[test]
fn both_delegate_signatures_are_required() {
    let mut a = Approval::new();
    let SorobanCredentials::AddressWithDelegates(ref mut c) = a.entry.credentials else {
        panic!()
    };
    let mut signer = c.delegates[0].clone();
    signer.signature = ScVal::Void;
    c.delegates = vec![signer].try_into().unwrap();
    a.store().unwrap_err();
}
