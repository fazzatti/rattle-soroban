//! Count successful SDK returns per contract, including nested policy calls.
//! Read the spec from the same bytes we registered. The SDK clears diagnostics
//! for the next top-level invocation, so sample immediately after each call.
use super::{
    basics::{counter, Counter, Greeting},
    collectible::{deploy, NftClient},
    payments::{Members, Payments, Status},
    rwa::{AssetClient, PolicyClient},
    support::*,
    vault::VaultClient,
};
use soroban_sdk::{
    testutils::Address as _,
    vec,
    xdr::{ContractEventBody, ContractId, ScAddress, ScSpecEntry, ScVal},
    Address, Env, String as Text, Symbol,
};
use std::collections::{BTreeMap, BTreeSet};

struct Coverage<'a> {
    env: &'a Env,
    contracts: BTreeMap<ContractId, &'static str>,
    missing: BTreeSet<(&'static str, String)>,
    total: usize,
}

impl<'a> Coverage<'a> {
    fn new(env: &'a Env) -> Self {
        Self {
            env,
            contracts: BTreeMap::new(),
            missing: BTreeSet::new(),
            total: 0,
        }
    }

    fn watch(&mut self, name: &'static str, id: &Address, wasm: &[u8]) {
        let ScAddress::Contract(key) = ScAddress::from(id) else {
            panic!("expected a contract")
        };
        assert!(self.contracts.insert(key, name).is_none());
        for entry in soroban_spec::read::from_wasm(wasm).unwrap() {
            if let ScSpecEntry::FunctionV0(f) = entry {
                assert!(self
                    .missing
                    .insert((name, f.name.0.to_utf8_string().unwrap())));
                self.total += 1;
            }
        }
        self.record();
    }

    fn invoke<T>(&mut self, f: impl FnOnce() -> T) -> T {
        let result = f();
        self.record();
        result
    }

    fn record(&mut self) {
        for event in self.env.host().get_diagnostic_events().unwrap().0 {
            if event.failed_call {
                continue;
            }
            let Some(&name) = event
                .event
                .contract_id
                .as_ref()
                .and_then(|id| self.contracts.get(id))
            else {
                continue;
            };
            let ContractEventBody::V0(body) = event.event.body;
            if let [ScVal::Symbol(kind), ScVal::Symbol(method)] = body.topics.as_slice() {
                if kind.0.as_slice() == b"fn_return" {
                    self.missing
                        .remove(&(name, method.0.to_utf8_string().unwrap()));
                }
            }
        }
    }

    fn finish(self, expected: usize) {
        assert!(
            self.missing.is_empty(),
            "no successful return for {:?}",
            self.missing
        );
        assert_eq!(self.total, expected, "review the new contract surface");
    }
}

#[test]
fn hello_and_both_counters_return_their_declared_values() {
    let e = environment();
    e.mock_all_auths();
    let mut trace = Coverage::new(&e);
    let greeting = e.register(HELLO.as_slice(), ());
    trace.watch("hello", &greeting, &HELLO);
    assert_eq!(
        trace.invoke(|| Greeting::new(&e, &greeting).hello()),
        Text::from_str(&e, "Hello, World!")
    );
    let id = counter(&e, &Address::generate(&e));
    trace.watch("counter", &id, &COUNTER);
    let c = Counter::new(&e, &id);
    assert_eq!(trace.invoke(|| c.increment()), 1);
    assert_eq!(trace.invoke(|| c.restricted_increment()), 1);
    assert_eq!(trace.invoke(|| c.increment()), 2);
    assert_eq!(trace.invoke(|| c.get()), 2);
    assert_eq!(trace.invoke(|| c.restricted_get()), 1);
    trace.finish(6);
}

#[test]
fn membership_billing_collects_the_first_invoice_and_cancels_the_renewal() {
    let e = environment();
    e.mock_all_auths();
    let merchant = Address::generate(&e);
    let payer = Address::generate(&e);
    let asset = asset(&e, &payer);
    let mut trace = Coverage::new(&e);
    let registry = membership(&e, &merchant);
    trace.watch("membership", &registry, &MEMBERSHIP);
    let club = Members::new(&e, &registry);
    let id = invoice(&e, &merchant, &asset);
    trace.watch("invoice", &id, &INVOICE);
    let bills = Payments::new(&e, &id);
    trace.invoke(|| bills.create(&1, &payer, &200, &2_000));
    trace.invoke(|| bills.pay(&1));
    assert_eq!(trace.invoke(|| bills.get(&1)).status, Status::Paid);
    trace.invoke(|| club.grant(&payer, &110));
    assert!(trace.invoke(|| club.active(&payer)));
    trace.invoke(|| bills.create(&2, &payer, &200, &2_500));
    trace.invoke(|| club.revoke(&payer));
    trace.invoke(|| bills.cancel(&2));
    assert!(!trace.invoke(|| club.active(&payer)));
    assert_eq!(trace.invoke(|| bills.get(&2)).status, Status::Cancelled);
    trace.finish(9);
}

#[test]
fn the_vault_can_close_all_positions_after_a_share_sale() {
    let e = environment();
    e.mock_all_auths();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let asset = asset(&e, &alice);
    let mut trace = Coverage::new(&e);
    let id = vault(&e, &asset);
    trace.watch("vault", &id, &VAULT);
    let v = VaultClient::new(&e, &id);
    assert_eq!(
        trace.invoke(|| v.name()),
        Text::from_str(&e, "Testnet Vault Share")
    );
    assert_eq!(trace.invoke(|| v.symbol()), Text::from_str(&e, "TVS"));
    assert_eq!(trace.invoke(|| v.decimals()), 7);
    assert_eq!(trace.invoke(|| v.query_asset()), asset);
    assert!(trace.invoke(|| v.max_deposit(&alice)) >= 80);
    let quoted = trace.invoke(|| v.preview_deposit(&80));
    assert_eq!(trace.invoke(|| v.convert_to_shares(&80)), quoted);
    assert_eq!(
        trace.invoke(|| v.deposit(&80, &alice, &alice, &alice)),
        quoted
    );
    assert!(trace.invoke(|| v.max_mint(&alice)) >= 20);
    let cost = trace.invoke(|| v.preview_mint(&20));
    assert_eq!(trace.invoke(|| v.mint(&20, &alice, &alice, &alice)), cost);
    trace.invoke(|| v.transfer(&alice, &bob, &15));
    trace.invoke(|| v.approve(&alice, &bob, &18, &110));
    trace.invoke(|| v.transfer_from(&bob, &alice, &bob, &10));
    assert_eq!(trace.invoke(|| v.allowance(&alice, &bob)), 8);
    assert_eq!(trace.invoke(|| v.balance(&bob)), 25);
    assert_eq!(trace.invoke(|| v.max_redeem(&bob)), 25);
    let proceeds = trace.invoke(|| v.preview_redeem(&25));
    assert_eq!(trace.invoke(|| v.convert_to_assets(&25)), proceeds);
    assert_eq!(trace.invoke(|| v.redeem(&25, &bob, &bob, &bob)), proceeds);
    let remaining = trace.invoke(|| v.max_withdraw(&alice));
    assert_eq!(remaining, 75);
    let shares = trace.invoke(|| v.preview_withdraw(&remaining));
    assert_eq!(
        trace.invoke(|| v.withdraw(&remaining, &alice, &alice, &alice)),
        shares
    );
    assert_eq!(trace.invoke(|| v.total_supply()), 0);
    assert_eq!(trace.invoke(|| v.total_assets()), 0);
    assert_eq!(
        soroban_sdk::token::Client::new(&e, &asset).balance(&bob),
        25
    );
    trace.finish(26);
}

#[test]
fn a_gallery_keeps_royalties_and_owner_indexes_consistent_through_resales() {
    let e = environment();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let artist = Address::generate(&e);
    let broker = Address::generate(&e);
    let buyer = Address::generate(&e);
    let mut trace = Coverage::new(&e);
    let id = deploy(&e, &owner);
    trace.watch("collectible", &id, &COLLECTIBLE);
    let c = NftClient::new(&e, &id);
    assert_eq!(trace.invoke(|| c.name()), Text::from_str(&e, "Gallery"));
    assert_eq!(trace.invoke(|| c.symbol()), Text::from_str(&e, "ART"));
    trace.invoke(|| c.set_default_royalty(&owner, &250, &owner));
    assert_eq!(trace.invoke(|| c.mint(&artist)), 0);
    assert_eq!(trace.invoke(|| c.mint_range(&artist, &2)), 1);
    let work = trace.invoke(|| c.mint_with_royalty(&artist, &artist, &600));
    assert_eq!(
        trace.invoke(|| c.token_uri(&work)),
        Text::from_str(&e, "ipfs://gallery/3")
    );
    trace.invoke(|| c.set_token_royalty(&work, &artist, &450, &owner));
    assert_eq!(
        trace.invoke(|| c.royalty_info(&work, &1_000)),
        (artist.clone(), 45)
    );
    trace.invoke(|| c.approve(&artist, &broker, &work, &130));
    assert_eq!(trace.invoke(|| c.get_approved(&work)), Some(broker.clone()));
    trace.invoke(|| c.transfer_from(&broker, &artist, &buyer, &work));
    assert_eq!(trace.invoke(|| c.owner_of(&work)), buyer);
    trace.invoke(|| c.remove_token_royalty(&work, &owner));
    assert_eq!(trace.invoke(|| c.royalty_info(&work, &1_000)), (owner, 25));
    trace.invoke(|| c.transfer(&artist, &buyer, &0));
    trace.invoke(|| c.approve_for_all(&artist, &broker, &110));
    assert!(trace.invoke(|| c.is_approved_for_all(&artist, &broker)));
    trace.invoke(|| c.burn_from(&broker, &artist, &1));
    trace.invoke(|| c.burn(&buyer, &0));
    assert_eq!(trace.invoke(|| c.total_supply()), 2);
    assert_eq!(trace.invoke(|| c.balance(&buyer)), 1);
    assert_eq!(trace.invoke(|| c.get_owner_token_id(&buyer, &0)), work);
    assert_eq!(trace.invoke(|| c.get_token_id(&0)), 2);
    trace.finish(24);
}

#[test]
fn regulated_issuance_through_recovery_and_a_full_administrative_handoff() {
    let e = environment();
    e.mock_all_auths();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let backup = Address::generate(&e);
    let mut trace = Coverage::new(&e);
    let verifier = policy(&e, &admin, &manager);
    trace.watch("policy", &verifier, &POLICY);
    let p = PolicyClient::new(&e, &verifier);
    let id = rwa(&e, &admin, &manager, &verifier);
    trace.watch("rwa", &id, &RWA);
    let t = AssetClient::new(&e, &id);

    trace.invoke(|| p.bind_token(&id, &admin));
    trace.invoke(|| p.set_country(&2, &true));
    trace.invoke(|| p.set_eligibility(&alice, &1, &2_000));
    trace.invoke(|| p.set_eligibility(&bob, &2, &2_000));
    trace.invoke(|| p.set_eligibility(&backup, &1, &2_000));
    assert!(trace.invoke(|| p.is_eligible(&bob)));
    trace.invoke(|| t.set_compliance(&verifier, &manager));
    trace.invoke(|| t.set_identity_verifier(&verifier, &manager));
    assert_eq!(trace.invoke(|| t.compliance()), verifier);
    assert_eq!(trace.invoke(|| t.identity_verifier()), verifier);
    assert!(t.try_onchain_id().is_err());
    assert!(t.try_version().is_err());
    // The old constructor stored the issuer and exposed version "1".
    // Exercise the successful getter paths on an upgraded instance too.
    e.as_contract(&id, || {
        e.storage()
            .instance()
            .set(&Symbol::new(&e, "IssuerID"), &admin);
    });
    assert_eq!(trace.invoke(|| t.onchain_id()), admin);
    assert_eq!(
        trace.invoke(|| t.name()),
        Text::from_str(&e, "Testnet Participation Unit")
    );
    assert_eq!(trace.invoke(|| t.symbol()), Text::from_str(&e, "TPU"));
    assert_eq!(trace.invoke(|| t.version()), Text::from_str(&e, "1"));
    assert_eq!(trace.invoke(|| t.decimals()), 7);

    let lead = Symbol::new(&e, "manager");
    let role = Symbol::new(&e, "reviewer");
    trace.invoke(|| t.set_role_admin(&role, &lead));
    assert_eq!(trace.invoke(|| t.get_role_admin(&role)), Some(lead.clone()));
    trace.invoke(|| t.grant_role(&alice, &role, &manager));
    assert_eq!(trace.invoke(|| t.has_role(&alice, &role)), Some(0));
    assert_eq!(trace.invoke(|| t.get_role_member_count(&role)), 1);
    assert_eq!(trace.invoke(|| t.get_role_member(&role, &0)), alice);
    trace.invoke(|| t.revoke_role(&alice, &role, &manager));
    assert_eq!(
        trace.invoke(|| t.get_existing_roles()),
        vec![&e, lead.clone()]
    );

    let holders = vec![&e, alice.clone(), bob.clone()];
    trace.invoke(|| t.mint(&alice, &1_000, &manager));
    trace.invoke(|| t.batch_mint(&holders, &vec![&e, 100, 200], &manager));
    trace.invoke(|| t.burn(&alice, &50, &manager));
    trace.invoke(|| t.batch_burn(&holders, &vec![&e, 20, 40], &manager));
    trace.invoke(|| t.transfer(&alice, &bob, &100));
    trace.invoke(|| t.batch_transfer(&alice, &vec![&e, bob.clone()], &vec![&e, 50]));
    trace.invoke(|| t.forced_transfer(&bob, &alice, &30, &manager));
    trace.invoke(|| t.approve(&alice, &manager, &25, &120));
    assert!(t.try_transfer_from(&manager, &alice, &bob, &26).is_err());
    assert_eq!(trace.invoke(|| t.allowance(&alice, &manager)), 25);
    // Only the two holders need eligibility. The spender needs an allowance.
    trace.invoke(|| t.transfer_from(&manager, &alice, &bob, &20));
    assert_eq!(trace.invoke(|| t.allowance(&alice, &manager)), 5);
    trace.invoke(|| {
        t.batch_forced_transfer(
            &vec![&e, bob.clone()],
            &vec![&e, alice.clone()],
            &vec![&e, 10],
            &manager,
        )
    });
    assert_eq!(trace.invoke(|| t.total_supply()), 1_190);
    assert_eq!(trace.invoke(|| t.balance(&alice)), 900);
    assert_eq!(trace.invoke(|| t.balance(&bob)), 290);

    trace.invoke(|| t.freeze_partial_tokens(&alice, &100, &manager));
    trace.invoke(|| t.unfreeze_partial_tokens(&alice, &70, &manager));
    trace.invoke(|| t.batch_freeze_partial_tokens(&holders, &vec![&e, 10, 20], &manager));
    trace.invoke(|| t.batch_unfreeze_partial_tokens(&holders, &vec![&e, 5, 10], &manager));
    assert_eq!(trace.invoke(|| t.get_frozen_tokens(&alice)), 35);
    trace.invoke(|| t.pause(&admin));
    assert!(trace.invoke(|| t.paused()));
    trace.invoke(|| t.batch_set_address_frozen(&holders, &vec![&e, true, true], &manager));
    trace.invoke(|| t.set_address_frozen(&bob, &false, &manager));
    trace.invoke(|| t.unpause(&admin));
    assert!(trace.invoke(|| t.is_frozen(&alice)));
    trace.invoke(|| p.approve_recovery(&alice, &bob, &1_500));
    trace.invoke(|| p.cancel_recovery(&alice));
    assert_eq!(trace.invoke(|| p.recovery_target(&alice)), None);
    trace.invoke(|| p.approve_recovery(&alice, &backup, &1_500));
    assert_eq!(
        trace.invoke(|| p.recovery_target(&alice)),
        Some(backup.clone())
    );
    assert!(trace.invoke(|| t.recover_balance(&alice, &backup, &manager)));
    assert!(trace.invoke(|| t.is_frozen(&backup)));
    assert_eq!(trace.invoke(|| p.recovery_target(&alice)), None);
    assert_eq!(trace.invoke(|| t.balance(&backup)), 900);
    assert_eq!(trace.invoke(|| t.get_frozen_tokens(&backup)), 35);

    trace.invoke(|| t.transfer_admin_role(&bob, &110));
    trace.invoke(|| t.accept_admin_transfer());
    assert_eq!(trace.invoke(|| t.get_admin()), Some(bob));
    trace.invoke(|| t.renounce_role(&lead, &manager));
    trace.invoke(|| t.renounce_admin());
    assert_eq!(trace.invoke(|| t.get_admin()), None);
    trace.finish(60);
}

#[test]
fn shipping_returns_all_four_entries_and_requires_the_owner() {
    use super::native::shipping::ShippingClient;
    let e = environment();
    let owner = Address::generate(&e);
    let mut trace = Coverage::new(&e);
    let contract = e.register(SHIPPING.as_slice(), ());
    trace.watch("shipping", &contract, &SHIPPING);
    let client = ShippingClient::new(&e, &contract);
    let batch = vec![&e, 750u32, 1001, 2000];
    assert_eq!(trace.invoke(|| client.units(&1001)), 2);
    assert_eq!(trace.invoke(|| client.quote(&batch, &125, &None)), 625);
    e.set_auths(&[]);
    assert!(client.try_save(&owner, &batch, &125, &None).is_err());
    assert_eq!(trace.invoke(|| client.latest(&owner)), None);
    e.mock_all_auths();
    assert_eq!(
        trace.invoke(|| client.save(&owner, &batch, &125, &None)),
        625
    );
    assert_eq!(e.auths()[0].0, owner);
    assert_eq!(trace.invoke(|| client.latest(&owner)), Some(625));
    trace.finish(4);
}

#[test]
fn credits_exposes_the_whole_token_interface_to_the_sdk_client() {
    use soroban_sdk::token::TokenClient;
    let e = environment();
    let owner = Address::generate(&e);
    let vendor = Address::generate(&e);
    let helper = Address::generate(&e);
    let mut trace = Coverage::new(&e);
    let id = e.register(CREDITS.as_slice(), (&owner, 100i128));
    trace.watch("credits", &id, &CREDITS);
    let token = TokenClient::new(&e, &id);
    assert_eq!(
        trace.invoke(|| token.name()),
        Text::from_str(&e, "Workshop Credits")
    );
    assert_eq!(trace.invoke(|| token.symbol()), Text::from_str(&e, "WORK"));
    assert_eq!(trace.invoke(|| token.decimals()), 0);
    e.set_auths(&[]);
    assert!(token.try_approve(&owner, &helper, &25, &101).is_err());
    assert_eq!(trace.invoke(|| token.allowance(&owner, &helper)), 0);
    e.mock_all_auths();
    trace.invoke(|| token.transfer(&owner, &vendor, &15));
    trace.invoke(|| token.approve(&owner, &helper, &25, &101));
    trace.invoke(|| token.transfer_from(&helper, &owner, &vendor, &10));
    trace.invoke(|| token.burn_from(&helper, &owner, &5));
    trace.invoke(|| token.burn(&vendor, &2));
    assert_eq!(trace.invoke(|| token.balance(&owner)), 70);
    assert_eq!(trace.invoke(|| token.balance(&vendor)), 23);
    assert_eq!(trace.invoke(|| token.allowance(&owner, &helper)), 10);
    trace.finish(11);
}

#[test]
fn pickup_keeps_a_closed_receipt_and_reports_every_entrypoint() {
    use super::native::pickup::PickupClient;
    let e = environment();
    e.mock_all_auths();
    let sender = Address::generate(&e);
    let beneficiary = Address::generate(&e);
    let coin = asset(&e, &sender);
    let mut trace = Coverage::new(&e);
    let id = e.register(PICKUP.as_slice(), (&coin,));
    trace.watch("pickup", &id, &PICKUP);
    let c = PickupClient::new(&e, &id);
    trace.invoke(|| c.fund(&sender, &7, &beneficiary, &3, &1010));
    assert!(!trace.invoke(|| c.receipt(&sender, &7)).closed);
    trace.invoke(|| c.release(&sender, &7, &false));
    assert!(trace.invoke(|| c.receipt(&sender, &7)).closed);
    trace.finish(4);
}
