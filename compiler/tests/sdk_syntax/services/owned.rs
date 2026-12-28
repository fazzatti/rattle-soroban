//! Private helper parameters constrain the SDK owner and the mode of
//! passing it. An inlined call retains the caller's proof obligations.
use crate::{error, model, rejected};

const STORE: &str = r#"
    use soroban_sdk::storage::{Instance, Storage};
    type Local = Instance;
    fn load(s: &Local, key: u32) -> u32 {
        s.get(&key).unwrap_or(0)
    }
    fn save(s: Local, key: u32, n: u32) -> u32 {
        s.set(&key, &n);
        load(&s, key)
    }
    fn get(root: Storage, key:u32) -> u32 {
        let db = Storage::instance(&root);
        load(&db, key)
    }
    #[contractimpl] impl Test {
        // Type the domain independently so a rejected save argument
        // cannot leave store's specification without a storage schema.
        pub fn read(e:Env, k:u32) -> u32
            reads { instance[k] }
            ensures { result == instance[k].unwrap_or(0) }
        {
            e.storage().instance().get::<_,u32>(&k).unwrap_or(0)
        }
        pub fn store(e:Env, k:u32, n:u32) -> (u32,u32,u32)
            reads { instance[k] }
            modifies { instance[k] }
            ensures { result.0 == n && result.1 == n && result.2 == n }
            ensures { instance[k] == Some(n) }
        {
            let root = e.storage();
            let s: Local = root.instance();
            let a = save(s, k, n);
            let b = get(root.clone(), k);
            (a, b, get(root, k))
        }
    }"#;

#[test]
fn owned_storage_and_borrowed_aliases_use_the_same_domain() {
    model(STORE);
    let wrong = STORE.replace("result.2 == n", "result.2 != n");
    assert!(rejected(&wrong).contains("ensures"));
    for (from, to, why) in [
        ("save(s, k", "save(&s, k", "owned Instance"),
        ("save(s, k", "save(root.temporary(), k", "owned Instance"),
        ("load(&s, key)", "load(s, key)", "borrowed Instance"),
        (
            "Storage::instance(&root)",
            "Storage::instance(root)",
            "borrow the Storage",
        ),
        (
            "let b = get(root.clone(), k);",
            "let b = load(&s, k);",
            "borrowed Instance",
        ),
        (
            "let b = get(root.clone(), k);",
            "let b = get(root, k);",
            "owned Storage",
        ),
        ("save(s: Local", "save(s: &mut Local", "immutable &"),
    ] {
        let why_observed = error(&STORE.replace(from, to));
        assert!(why_observed.contains(why), "{to}: {why_observed}");
    }
}

const CLIENT: &str = r#"
    #[contractclient(name="Reader")] trait Desk { fn read(n:u32) -> u32; }
    #[contractclient(name="Other")] trait Alternate { fn read(n:u32) -> u32; }
    type Peer<'a> = Reader<'a>;
    fn lookup(c: &Reader<'_>, n:u32) -> u32 { c.read(&n) }
    fn route(mut c: Peer<'_>, b:Address, n:u32) -> (u32,u32) {
        let old = lookup(&c, n);
        c.address = b;
        (old, lookup(&c, n))
    }
    #[contractimpl] impl Test {
        pub fn compare(e:Env,a:Address,b:Address,n:u32) -> (u32,u32,u32)
            calls { Reader::new(&e,&a).read(&n), Reader::new(&e,&b).read(&n) }
            ensures { result.0 == response(0) && result.1 == response(1) && result.2 == 1 }
        {
            let mut count=0u32;
            let r=route(Peer::new(&e,&{count+=1; a}), b, n);
            (r.0, r.1, count)
        }
    }"#;

#[test]
fn generated_client_capture_retains_argument_effects_and_call_targets() {
    model(CLIENT);
    assert!(rejected(&CLIENT.replace("result.2 == 1", "result.2 == 2")).contains("ensures"));
    for (from, to, why) in [
        ("route(Peer::new", "route(&Peer::new", "owned Reader"),
        ("route(Peer::new", "route(Other::new", "owned Reader"),
        ("lookup(&c, n)", "lookup(c, n)", "borrowed Reader"),
        ("route(mut c:", "route(c:", "let mut"),
        ("route(mut c:", "route(mut c: &", "immutable &"),
    ] {
        let why_observed = error(&CLIENT.replace(from, to));
        assert!(why_observed.contains(why), "{to}: {why_observed}");
    }
}

#[test]
fn an_owned_client_cannot_be_moved_during_a_shared_loan() {
    let source = r#"
        #[contractclient(name="Reader")] trait Desk { fn read() -> u32; }
        fn choose(a:&Reader<'_>, b:Reader<'_>) -> u32 { a.read() + b.read() }
        #[contractimpl] impl Test {
            pub fn check(e:Env, to:Address) -> u32 {
                let mut c = Reader::new(&e, &to);
                choose(&c, c)
            }
        }"#;
    assert!(error(source).contains("cannot move a borrowed SDK client"));
    let immutable = source.replace("let mut c", "let c");
    assert!(error(&immutable).contains("cannot move a borrowed SDK client"));
}

#[test]
fn token_client_lifetime_aliases_and_owned_deployers_keep_their_targets() {
    model(
        r#"
        use soroban_sdk::token::TokenClient;
        use soroban_sdk::deploy::DeployerWithAddress;
        type Asset<'a> = TokenClient<'a>;
        fn amount<'a>(c:Asset<'a>, who:&Address) -> i128 { c.balance(who) }
        fn predict(d:DeployerWithAddress) -> Address { d.deployed_address() }
        #[contractimpl] impl Test {
            pub fn balance(e:Env, asset:Address, who:Address) -> i128
                calls { token::balance(asset, who) }
                ensures { result == response(0) }
            {
                let client = TokenClient::new(&e, &asset);
                amount(client, &who)
            }
            pub fn id(e:Env, salt:BytesN<32>) -> (Address, u32)
                uses { get_contract_id }
                ensures { result.1 == 1 }
            {
                let mut visits=0u32;
                let who = predict(e.deployer().with_current_contract({visits+=1; salt}));
                (who, visits)
            }
        }"#,
    );
}
