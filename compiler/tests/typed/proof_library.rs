//! Positive and negative controls for the proof-only surface. Broken
//! behaviors are well-typed contracts and must fail a specific obligation.
use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{analyze_source, compile_for, OptimizationGoal};

fn rejected(source: &str, expected: &str) {
    let message = proof_error(source);
    assert!(message.contains(expected), "wanted {expected}: {message}");
}

fn invalid(source: &str, expected: &str) {
    let message = diagnostic(source);
    assert!(message.contains(expected), "wanted {expected}: {message}");
}

const FIRST: &str = r#"
#[contracterror] #[repr(u32)] pub enum Problem { Empty=7, Limit=8 }
#[contract] pub struct Vault;
#[contractimpl] impl Vault {
    pub fn debit(env:Env,n:u32,limit:u32) -> u32
        requires { n > 0 && n <= limit }
        rejects { n == 0 => Problem::Empty, n > limit => Problem::Limit }
        cover { n == limit }
        ensures { result == n }
    {
        assert_with_error!(&env,n > 0,Problem::Empty);
        assert_with_error!(&env,n <= limit,Problem::Limit);
        n
    }
}"#;

#[test]
fn complete_disjoint_errors_differ_from_just_trapping() {
    model(FIRST);
    rejected(
        &FIRST.replace("n > 0,Problem::Empty", "n > 0,Problem::Limit"),
        "contract error 7",
    );
    rejected(
        &FIRST.replace("n > limit =>", "n >= limit =>"),
        "contract error 8",
    );
    rejected(
        &FIRST.replace("n > limit =>", "n > limit && limit > 0 =>"),
        "account for every input",
    );
    rejected(
        &FIRST.replace("cover { n == limit }", "cover { n == 0 }"),
        "unreachable verification case",
    );
    rejected(
        &FIRST.replace("n > limit =>", "false =>"),
        "account for every input",
    );
    rejected(
        &FIRST.replace("n > limit =>", "false => Problem::Empty, n > limit =>"),
        "unreachable verification case",
    );
    rejected(
        &FIRST.replace(
            "assert_with_error!(&env,n > 0,Problem::Empty);",
            "assert!(n > 0);",
        ),
        "contract error 7",
    );
    invalid(
        &FIRST.replace("=> Problem::Limit", "=> Problem::Unknown"),
        "contract error",
    );
    invalid(&FIRST.replace("n == 0 =>", "result == 0 =>"), "entry-state");
    invalid(&FIRST.replace("n == 0 =>", "n == 0,"), "=>");
    invalid(&FIRST.replace("cover { n == limit }", "cover {}"), "cover");
}

#[test]
fn returned_errors_and_caught_errors_have_different_boundaries() {
    let result = r#"
    #[contracterror] #[repr(u32)] pub enum Fault { Bad=7, Other=9 }
    #[contract] pub struct Check;
    #[contractimpl] impl Check {
        pub fn read(n:u32)->Result<u32,Fault>
            requires { n > 0 }
            rejects { n==0 => Fault::Bad }
        { if n==0 {Err(Fault::Bad)} else {Ok(n)} }
    }"#;
    model(result);
    rejected(
        &result.replace("Err(Fault::Bad)", "Err(Fault::Other)"),
        "contract error 7",
    );
    let caught = result.replace("if n==0 {Err(Fault::Bad)} else {Ok(n)}",
        "let local:Result<u32,Fault> = if n==0 {Err(Fault::Bad)} else {Ok(n)}; Ok(local.unwrap_or(0))");
    rejected(&caught, "contract error 7");
    let dynamic = FIRST.replace(
        "n > 0,Problem::Empty",
        "n > 0,Error::from_contract_error(7)",
    );
    model(&dynamic);
    rejected(&dynamic.replace("error(7)", "error(9)"), "contract error 7");
}

const QUOTES: &str = r#"
#[contract] pub fn quotes(asset:Address, live:bool)->i128
    calls { if live { price: token::balance(asset,asset) }, next: token::balance(asset,asset) }
    ensures { result == response(next) }
    ensures { !live || response(price) == response(0) }
{
    if live {token::balance(asset,asset);}
    token::balance(asset,asset)
}"#;

#[test]
fn identical_calls_have_independent_named_results_and_availability() {
    model(QUOTES);
    let raw = contract(QUOTES);
    let info = analyze_source(&raw).unwrap();
    assert_eq!(info.named_responses["quotes"]["next"], "i128");
    let positional = raw
        .replace("price: ", "")
        .replace("next: ", "")
        .replace("response(next)", "response(1)")
        .replace("response(price)", "response(0)");
    for mode in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let build = |s| compile_for(s, true, mode).unwrap().wasm;
        assert_eq!(build(&raw), build(&positional));
    }
    rejected(
        &QUOTES.replace(
            "result == response(next)",
            "!live || result == response(price)",
        ),
        "ensures",
    );
    rejected(
        &QUOTES.replace("!live || response(price)", "response(price)"),
        "used on a path",
    );
    invalid(&QUOTES.replace("next:", "price:"), "unique call label");
    invalid(
        &QUOTES.replace("response(next)", "response(other)"),
        "unknown response label",
    );
    invalid(
        &QUOTES.replace("response(next)", "response(asset::next)"),
        "expected a response label",
    );
    invalid(
        &format!("#[view] fn response(x:i128)->i128 {{x}} {QUOTES}"),
        "reserved declaration response",
    );
}

#[test]
fn named_cases_require_defined_live_observations_and_never_weaken_a_law() {
    let cases = r#"
    #[contract] pub fn twice(x:u32)->u32
        cover { exact: x == 3 && result == 6 }
        cover { nonzero: result / x == 2, }
        ensures { result == x * 2 }
    { x * 2 }"#;
    model(cases);
    rejected(&cases.replace("result == 6", "result == 5"), "exact");
    rejected(&cases.replace("result / x", "result / (x-x)"), "nonzero");
    rejected(
        &cases.replace("result == x * 2", "result == x * 2 && x > 0"),
        "ensures",
    );
    invalid(&cases.replace("nonzero:", "exact:"), "unique case");
    invalid(
        &cases.replace("nonzero:", "second: true, nonzero:"),
        "own cover",
    );
    let scoped = QUOTES.replace(
        "ensures { result == response(next) }",
        "cover { sampled: response(price) == 42 } ensures { result == response(next) }",
    );
    assert!(scoped.contains("sampled"));
    model(&scoped);
    rejected(
        &scoped.replace("sampled: ", "sampled: !live && "),
        "sampled",
    );
}

const LEASE: &str = r#"
#[persistent] static Books:Table<Address,u32>;
#[contract] pub fn touch(owner:Address,lo:u32,hi:u32)
    reads { Books[owner] }
    renews { if Books.has(owner) { Books[owner].extend_ttl(3, 6) } }
    ensures { !Books.has(owner) || live_until(Books[owner]) >= old(live_until(Books[owner])) }
    cover { !Books.has(owner) }
    cover { Books.has(owner) }
{
    if Books.has(owner) { Books.extend_ttl(owner,3,6); }
}"#;

#[test]
fn lifetime_permissions_cannot_substitute_for_required_requests() {
    model(LEASE);
    // The table method and indexed spelling bind the same renewal key.
    let table = LEASE.replace(
        "Books[owner].extend_ttl(3, 6)",
        "Books.extend_ttl(owner,3,6)",
    );
    model(&table);
    rejected(&table.replacen("owner,3,6", "owner,4,6", 1), "renews");
    let missing = LEASE.replace("Books.extend_ttl(owner,3,6);", "");
    rejected(&missing, "renews");
    model(&missing.replace("renews", "modifies"));
    rejected(&LEASE.replace("owner,3,6", "owner,4,6"), "renews");
    rejected(
        &LEASE.replace("owner,3,6);", "owner,3,6); Books.extend_ttl(owner,3,6);"),
        "renews",
    );
    let limited = LEASE
        .replace("extend_ttl(3, 6)", "extend_ttl_with_limits(6, 2, 4)")
        .replace("extend_ttl(owner,3,6)", "extend_ttl_v2(owner,6,2,4)");
    model(&limited);
    rejected(&limited.replace("6, 2, 4", "6, 2, 5"), "renews");
    invalid(
        &LEASE.replace(
            "renews",
            "modifies { Books[owner].extend_ttl(3, 6) } renews",
        ),
        "not both",
    );
    invalid(
        &LEASE.replace("Books[owner].extend_ttl(3, 6)", "Books[owner]"),
        "expects a keyed",
    );
    invalid(
        &LEASE.replace("live_until(Books[owner])", "live_until(owner)"),
        "live_until expects",
    );
    rejected(
        &LEASE.replace("!Books.has(owner) || ", ""),
        "undefined specification",
    );
    rejected(
        &LEASE.replace("#[persistent]", "#[temporary]"),
        "undefined specification",
    );
    rejected(
        &LEASE
            .replace("extend_ttl(3, 6)", "extend_ttl(9, 6)")
            .replace("owner,3,6", "owner,9,6"),
        "undefined specification",
    );
}

#[test]
fn a_removed_or_new_entry_does_not_inherit_the_old_deadline() {
    let source = r#"
        #[persistent] static Books:Table<Address,u32>;
        #[contract] pub fn replace(owner:Address)
            modifies { Books[owner] }
            ensures { Books.has(owner) }
            ensures { live_until(Books[owner]) >= env::get_ledger_sequence() }
        { Books.remove(owner); Books.set(owner,7); }"#;
    model(source);
    rejected(
        &source.replace(" >= env::get_ledger_sequence()", " == 0"),
        "ensures",
    );
    rejected(
        &source
            .replace(" Books.set(owner,7);", "")
            .replace("ensures { Books.has(owner) }", ""),
        "undefined specification",
    );
}

const MOVE: &str = r#"
use rattle::proof::fungible;
#[persistent] static Balance:Table<Address,i128>;
#[contract] pub fn send(from:Address,to:Address,other:Address,n:i128)
    modifies { Balance[from], Balance[to], Balance[other] }
    requires { fungible::can_move(Balance, from, to, n) }
    apply { fungible::move_exact(Balance,from,to,n) }
    cover { from == to && n>0 }
    cover { from != to && n==0 }
{
    assert!(n>=0 && Balance.get_or(from,0)>=n);
    Balance.set(from,Balance.get_or(from,0)-n);
    Balance.set(to,Balance.get_or(to,0)+n);
}"#;

#[test]
fn a_wider_local_permission_cannot_weaken_an_imported_frame() {
    model(MOVE);
    rejected(
        &MOVE.replace(
            "    Balance.set(to",
            "    Balance.set(other,Balance.get_or(other,0)); Balance.set(to",
        ),
        "confines",
    );
    rejected(
        &MOVE.replace("get_or(to,0)+n", "get_or(to,0)+0"),
        "move_exact",
    );
    rejected(&MOVE.replace("n>=0 && ", ""), "traps_if");
    invalid(
        &MOVE.replace("from,to,n) }", "from,to,Balance[from]) }"),
        "bind a parameter",
    );
    invalid(
        &MOVE.replace("move_exact(Balance", "move_exact(Unknown"),
        "must be storage",
    );
    invalid(
        &MOVE.replace("can_move(", "maybe("),
        "unknown proof predicate",
    );
    invalid(
        &MOVE.replace("move_exact(", "choose("),
        "unknown proof rule",
    );
    invalid(
        &MOVE.replace("proof::fungible", "proof::missing"),
        "proof library",
    );
    invalid(
        &MOVE.replace(
            "assert!(n>=0",
            "assert!(fungible::can_move(Balance, from, to, n) && n>=0",
        ),
        "only available",
    );
    let hints = analyze_source(&contract(MOVE)).unwrap();
    assert!(hints
        .expansions
        .values()
        .flatten()
        .any(|line| line.contains("confines")));
}

const SUPPLY: &str = r#"
#[persistent] static Units:Table<Address,i128>;
#[instance] static Supply:i128;
invariant { Supply == sum(Units) }
invariant { for x in keys(Units) { Units[x] >= 0 } }
#[contract] pub fn __constructor()
    modifies { Supply }
{ Supply.set(0); }
#[contract] pub fn mint(owner:Address,n:i128)
    modifies { Supply, Units[owner] }
    requires { n == 0 }
{
    assert!(n >= 0);
    Supply.set(Supply.get_or(0) + n);
    Units.set(owner,Units.get_or(owner,0) + n);
}"#;

#[test]
fn induction_covers_new_writers_and_successes_outside_the_local_domain() {
    model(SUPPLY);
    rejected(
        &SUPPLY.replace("Supply.get_or(0) + n", "Supply.get_or(0)"),
        "preserve invariant",
    );
    rejected(
        &SUPPLY.replace("Supply.set(0);", "Supply.set(1);"),
        "establish invariant",
    );
    rejected(
        &format!(
            "{SUPPLY}
        #[contract] pub fn extra(owner:Address)
            modifies {{ Units[owner] }} {{ Units.set(owner,1); }}"
        ),
        "preserve invariant",
    );
    rejected(
        &SUPPLY.replace("Supply.set(0);", "assert!(Supply.has()); Supply.set(0);"),
        "invariant entry state",
    );
    let no_base = SUPPLY.replace("__constructor", "initialize");
    invalid(&no_base, "public __constructor");
    invalid(
        &SUPPLY.replace("sum(Units)", "total(Units)"),
        "expected sum",
    );
    invalid(&SUPPLY.replace("sum(Units)", "Units"), "expected sum");
    invalid(
        &SUPPLY.replace("#[persistent]", "#[temporary]"),
        "persistent or instance",
    );
    invalid(
        &SUPPLY.replace(
            "for x in keys(Units) { Units[x] >= 0 }",
            "Supply == sum(Units)",
        ),
        "duplicate contract invariant",
    );
    invalid(
        &SUPPLY.replace("Units[x] >= 0", "Units[x] > 0"),
        "use table",
    );
    invalid(
        &SUPPLY.replace("Units[x] >= 0", "Units[y] >= 0"),
        "bound address",
    );
    invalid(&SUPPLY.replace("Units[x] >= 0", "Units[x]"), "use table");
    invalid(
        &SUPPLY.replace("Units[x] >= 0", "Units[x] >= 0 && Units[x] >= 0"),
        "use table",
    );
    invalid(
        &SUPPLY.replace("Supply == sum(Units)", "Supply > 0"),
        "expected a supply",
    );
    invalid(
        &SUPPLY.replace("Supply == sum(Units)", "sum(Units) - Supply == Supply"),
        "burned",
    );
    invalid(
        &SUPPLY.replace(
            "Supply == sum(Units)",
            "sum(Units) + burned(Missing) == Supply",
        ),
        "contract event",
    );
    invalid(
        &SUPPLY.replace("Supply == sum(Units)", "other(Units)"),
        "enumerated",
    );
}

#[test]
fn cover_can_require_a_specific_observable_refusal() {
    let expired = FIRST.replace(
        "cover { n == limit }",
        "cover { at_limit: n == limit } cover { empty: n == 0 => Problem::Empty }",
    );
    model(&expired);
    rejected(&expired.replace("empty: n == 0", "empty: n == 1"), "empty:");
    rejected(
        &expired.replace(
            "empty: n == 0 => Problem::Empty",
            "empty: n == 0 => Problem::Limit",
        ),
        "unreachable verification case",
    );
    invalid(
        &expired.replace("empty: n", "empty: result"),
        "pure specification",
    );
    invalid(
        &expired.replace("empty: n", "at_limit: n"),
        "unique case name",
    );
    invalid(
        &expired.replace("empty: n == 0 => Problem::Empty", "empty: (n == 0,)"),
        "2",
    );
}

#[test]
fn the_host_must_accept_a_renewal_even_without_a_deadline_observation() {
    let bare = LEASE
        .lines()
        .filter(|s| !s.contains("live_until("))
        .collect::<Vec<_>>()
        .join("\n");
    model(&bare);
    rejected(
        &bare
            .replace("owner,3,6", "owner,7,6")
            .replace("extend_ttl(3, 6)", "extend_ttl(7, 6)"),
        "accept these bounds",
    );
    rejected(
        &bare.replace("#[persistent]", "#[temporary]"),
        "accept these bounds",
    );
    let deleted = bare
        .replace("    reads", "    modifies { Books[owner] }\n    reads")
        .replace(
            "{ Books.extend_ttl(owner",
            "{ Books.remove(owner); Books.extend_ttl(owner",
        );
    rejected(&deleted, "must exist");
}

#[test]
fn threshold_cap_and_both_v2_bounds_have_different_consequences() {
    let law = |s: &str, condition: &str, result: &str| {
        let guard = format!("Books.has(owner) && {condition}");
        s.replace("    cover { !Books.has(owner) }",&format!(
            "    cover {{ threshold: {guard} }}\n    ensures {{ !({guard}) || live_until(Books[owner]) == {result} }}"
        ))
    };
    let early="env::get_ledger_sequence() == 100 && old(live_until(Books[owner])) == 104 && env::get_max_live_until_ledger() == 150";
    let exactly = &early.replace("104", "103");
    model(&law(LEASE, early, "104"));
    model(&law(LEASE, exactly, "106"));
    model(&law(LEASE, &exactly.replace("150", "105"), "105"));
    rejected(&law(LEASE, exactly, "103"), "ensures");
    let bounded = LEASE
        .replace("extend_ttl(3, 6)", "extend_ttl_with_limits(10, 3, 4)")
        .replace("extend_ttl(owner,3,6)", "extend_ttl_v2(owner,10,3,4)");
    model(&law(&bounded, exactly, "107"));
    model(&law(&bounded, &exactly.replace("150", "105"), "103"));
    model(&law(&bounded, &exactly.replace("150", "106"), "106"));
    rejected(&law(&bounded, exactly, "110"), "ensures");
}

#[test]
fn typed_groups_can_bind_standard_laws_without_allowing_group_recursion() {
    let source = MOVE
        .replace(
            "#[contract]",
            r#"
        conditions payment(a:Address,b:Address,value:i128) {
            apply { fungible::move_exact(Balance,a,b,value) }
            cover { alias: a == b && value > 0 }
        }
        #[contract]"#,
        )
        .replace(
            "apply { fungible::move_exact(Balance,from,to,n) }",
            "apply { payment(from,to,n) }",
        );
    model(&source);
    let wrong = source.replace("payment(from,to,n)", "payment(to,from,n)");
    for label in ["payment(", "move_exact("] {
        rejected(&wrong, label);
    }
    invalid(
        &source.replace("Balance,a,b,value", "Balance,a,b,n"),
        "payment(",
    );
    invalid(
        &source.replace(
            "fungible::move_exact(Balance,a,b,value)",
            "payment(a,b,value)",
        ),
        "apply groups directly",
    );
}

#[test]
fn reject_typographical_errors_in_entry_and_renewal_bindings() {
    let observe = |what: &str| LEASE.replace("live_until(Books[owner])", what);
    invalid(&observe("live_until(Books[lo])"), "Address");
    invalid(
        &observe("live_until(Missing[owner])"),
        "expects a persistent",
    );
    invalid(
        &format!(
            "#[instance] static Version:u32; {}",
            observe("live_until(Version[owner])")
        ),
        "expects a persistent",
    );
    invalid(
        &LEASE.replace("reads { Books[owner]", "reads { Books[lo]"),
        "Address",
    );
    invalid(
        &format!("#[view] fn live_until(x:u32)->u32 {{ x }} {LEASE}"),
        "ambiguous proof intrinsic",
    );
    invalid(
        &LEASE.replace(
            "Books[owner].extend_ttl(3, 6)",
            "choose_table()[owner].extend_ttl(3,6)",
        ),
        "expected a name",
    );
    for wrong in [
        "Missing[owner].extend_ttl(3,6)",
        "Books[owner].renew(3,6)",
        "owner.extend_ttl(3,6)",
    ] {
        let err = diagnostic(&LEASE.replace("Books[owner].extend_ttl(3, 6)", wrong));
        assert!(!err.is_empty(), "{wrong}");
    }
    invalid(&QUOTES.replace("next:", "next: +"), "expected");
}

#[test]
fn deadlines_are_scoped_to_the_exact_storage_slot() {
    let both = format!("#[persistent] static Pending:Table<Address,u32>; {LEASE}")
        .replace(
            "reads { Books[owner] }",
            "reads { Books[owner] } modifies { Pending[owner] }",
        )
        .replace(
            "if Books.has(owner) { Books.extend_ttl",
            "Pending.set(owner,lo); if Books.has(owner) { Books.extend_ttl",
        );
    model(&both);
}

#[test]
fn every_invariant_must_bind_one_real_table_and_every_write_must_be_modeled() {
    invalid(&SUPPLY.replace("sum(Units)", "sum(Lost)"), "unambiguous");
    invalid(&SUPPLY.replace("for x", "for _"), "bind one address");
    invalid(
        &SUPPLY.replace("Units[x] >= 0", "Units >= 0"),
        "bound address",
    );
    invalid(
        &SUPPLY.replace("Units[x] >= 0", "Units[x] >= 0 && true"),
        "use table",
    );
    invalid(
        &SUPPLY.replace("invariant { Supply", "#[view] invariant { Supply"),
        "file scope",
    );
    rejected(
        &format!(
            r#"{SUPPLY}
        #[contract] pub fn replace(env: Env, hash: BytesN<32>) reads {{}} {{
            env.deployer().update_current_contract_wasm(hash);
        }}"#
        ),
        "upgrade or untyped host writer",
    );
}

const SPLIT_GRANT: &str = r#"
use rattle::proof::grant;
#[persistent] static Amount: Table<(Address, Address),i128>;
#[persistent] static Deadline: Table<(Address, Address),u32>;
#[persistent] static Balance: Table<Address,i128>;
#[contract] pub fn check(env: Env, owner:Address, spender:Address, n:i128) -> bool
    reads { Amount[(owner,spender)], Deadline[(owner,spender)] }
    ensures { result == grant::available(grant::split(Amount[(owner,spender)],Deadline[(owner,spender)]),n) }
{
    let key = (owner, spender);
    n == 0 || (n > 0 && Amount.has(key) && Deadline.has(key)
        && Deadline.get_or(key,0) >= env.ledger().sequence() && Amount.get_or(key,0) >= n)
}"#;

#[test]
fn split_grants_have_two_presence_bits_and_no_implicit_error_order() {
    model(SPLIT_GRANT);
    rejected(&SPLIT_GRANT.replace("&& Deadline.has(key)", ""), "ensures");
    invalid(
        r#"use rattle::proof::grant;
        #[contracttype] pub struct Pair { pub owner: Address, pub spender: Address }
        #[contracttype] pub struct Limit { pub amount: i128, pub deadline: u32 }
        #[temporary] static Grants: Table<Pair, Limit>;
        #[contract] pub fn query(env: Env,k: Pair) -> i128
            ensures {result == grant::remaining(Grants[k])} { 0 }"#,
        "a grant record needs",
    );
    invalid(
        &SPLIT_GRANT.replace(
            "#[persistent] static Deadline",
            "#[temporary] static Deadline",
        ),
        "two persistent",
    );
    invalid(
        &SPLIT_GRANT.replace("env: Env, ", ""),
        "bind an SDK environment",
    );
    invalid(&SPLIT_GRANT.replace("    ensures", "    apply { grant::burn_errors(grant::split(Amount[(owner,spender)],Deadline[(owner,spender)]), Balance, owner, n, Fault) } ensures"), "requires a record grant");
}

#[test]
fn a_false_relational_claim_in_a_group_has_no_fabricated_expected_result() {
    let body = r#"
    conditions positive(x: u32) { ensures { x > 0 } }
    #[contract] pub fn echo(x:u32) -> u32 apply { positive(x) } { x }"#;
    let message = proof_error(body);
    assert!(
        message.contains("positive") && !message.contains("Equality right side"),
        "{message}"
    );
}

#[test]
fn a_strict_split_spend_checks_both_fields_at_the_inclusive_deadline() {
    let source = r#"
        use rattle::proof::grant;
        #[persistent] static Amount: Table<(Address,Address),i128>;
        #[persistent] static Deadline: Table<(Address,Address),u32>;
        #[contract] pub fn spend(env:Env, owner:Address, spender:Address, n:i128)
            reads { Amount[(owner,spender)], Deadline[(owner,spender)] }
            modifies { Amount[(owner,spender)] }
            apply { grant::spend(grant::split(Amount[(owner,spender)],Deadline[(owner,spender)]),n) }
            cover { n > 0 && Amount[(owner,spender)] == n && Deadline[(owner,spender)] == env.ledger().sequence() }
        {
            if n == 0 { return; }
            let key = (owner,spender);
            assert!(n > 0 && Deadline.has(key) && Deadline.get_or(key,0) >= env.ledger().sequence());
            let amount = Amount.get_or(key,0);
            assert!(amount >= n);
            Amount.set(key,amount-n);
        }"#;
    model(source);
    rejected(&source.replace("Deadline.has(key) && ", ""), "traps_if");
    rejected(&source.replace("amount-n", "amount"), "grant::spend");
}

#[test]
fn a_false_boolean_application_does_not_invent_an_equality() {
    let message = proof_error(
        r#"
        conditions enabled(flag:bool) { ensures { flag } }
        #[contract] pub fn check(allow:bool) -> bool apply { enabled(allow) } { allow }
    "#,
    );
    assert!(
        message.contains("enabled") && !message.contains("Equality left side"),
        "{message}"
    );
}
