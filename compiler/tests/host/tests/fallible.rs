//! Check the difference between a recoverable local error and a Soroban
//! invocation failure using the SDK host's committed state and error codes.
use rattle_soroban::{compile, verifier::verify};
use soroban_sdk::{contractclient, testutils::EnvTestConfig, vec, Address, Env, Error, Vec};
use std::sync::LazyLock;

#[contractclient(name = "Quotes")]
pub trait QuoteApi {
    fn reserve(e: Env, amount: u32) -> Result<u64, Error>;
    fn preview(e: Env, amount: u32) -> u32;
    fn uses(e: Env) -> u32;
    fn select(e: Env, values: Vec<u32>, index: u32) -> Option<u64>;
}

fn setup() -> (Env, Address) {
    static WASM: LazyLock<std::vec::Vec<u8>> = LazyLock::new(|| {
        let c = compile(include_str!("../../fixtures/fallible.rt"), true).unwrap();
        verify(&c.wasm, &c.checks.unwrap().contracts, None).unwrap();
        c.wasm
    });
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let id = e.register(WASM.as_slice(), ());
    (e, id)
}

#[test]
fn a_successful_operand_is_evaluated_once() {
    let (e, id) = setup();
    let quotes = Quotes::new(&e, &id);
    assert_eq!(quotes.reserve(&10), 30);
    assert_eq!(quotes.uses(), 1);
}

#[test]
fn a_propagated_error_preserves_the_contract_code_and_rolls_back_the_write() {
    let (e, id) = setup();
    let quotes = Quotes::new(&e, &id);
    assert_eq!(quotes.reserve(&10), 30);
    assert_eq!(
        quotes.try_reserve(&0),
        Err(Ok(Error::from_contract_error(5)))
    );
    assert_eq!(quotes.uses(), 1);
}

#[test]
fn overflow_returns_the_error_selected_by_ok_or() {
    let (e, id) = setup();
    let quotes = Quotes::new(&e, &id);
    assert_eq!(
        quotes.try_reserve(&1431655766),
        Err(Ok(Error::from_contract_error(8)))
    );
    assert_eq!(quotes.uses(), 0);
}

#[test]
fn a_private_error_can_be_matched_without_aborting_a_call() {
    let (e, id) = setup();
    assert_eq!(Quotes::new(&e, &id).preview(&0), 0);
}

#[test]
fn the_private_error_code_selects_the_correct_fallback() {
    let (e, id) = setup();
    assert_eq!(Quotes::new(&e, &id).preview(&u32::MAX), u32::MAX);
}

#[test]
fn absent_elements_propagate_none_without_trapping() {
    let (e, id) = setup();
    assert_eq!(Quotes::new(&e, &id).select(&vec![&e, 42], &1), None);
}

#[test]
fn an_optional_zero_is_widened_and_returned() {
    let (e, id) = setup();
    assert_eq!(Quotes::new(&e, &id).select(&vec![&e, 0], &0), Some(0));
}

#[contractclient(name = "Proxy")]
pub trait ProxyApi {
    fn direct(e: Env, service: Address, amount: u32) -> u64;
    fn forward(e: Env, service: Address, amount: u32) -> Result<u128, Error>;
    fn recover(e: Env, service: Address, amount: u32) -> u64;
}

fn proxy(e: &Env) -> Address {
    static PROXY: LazyLock<std::vec::Vec<u8>> = LazyLock::new(|| {
        let c = compile(include_str!("../../fixtures/fallible_client.rt"), true).unwrap();
        verify(&c.wasm, &c.checks.unwrap().contracts, None).unwrap();
        c.wasm
    });
    e.register(PROXY.as_slice(), ())
}

#[test]
fn an_ordinary_client_decodes_an_unwrapped_success() {
    let (e, service) = setup();
    assert_eq!(Proxy::new(&e, &proxy(&e)).direct(&service, &11), 33);
}

#[test]
fn a_fallible_client_invokes_the_service_only_once() {
    let (e, service) = setup();
    assert_eq!(Proxy::new(&e, &proxy(&e)).forward(&service, &19), 57);
    assert_eq!(Quotes::new(&e, &service).uses(), 1);
}

#[test]
fn forwarding_an_error_preserves_the_original_contract_error_code() {
    let (e, service) = setup();
    let result = Proxy::new(&e, &proxy(&e)).try_forward(&service, &0);
    assert_eq!(result, Err(Ok(Error::from_contract_error(5))));
    assert_eq!(Quotes::new(&e, &service).uses(), 0);
}

#[test]
fn a_recovered_failure_discards_writes_in_the_callee() {
    let (e, service) = setup();
    assert_eq!(Proxy::new(&e, &proxy(&e)).recover(&service, &u32::MAX), 0);
    assert_eq!(Quotes::new(&e, &service).uses(), 0);
}

#[path = "fallible/invoke.rs"]
pub mod invoke;

#[test]
fn a_generated_invocation_classifier_retains_the_sdk_failure_channel_and_call_effects() {
    use invoke::{Gateway, GatewayClient};
    let source = concat!("#![no_std]\n", include_str!("fallible/invoke.rs"));
    let module = rattle_soroban::compile_unverified(source).unwrap();
    let (e, service) = setup();
    let native = e.register(Gateway, ());
    let wasm = e.register(module.wasm.as_slice(), ());
    let quotes = Quotes::new(&e, &service);
    for (target, used) in [(&native, 0), (&wasm, 1)] {
        let client = GatewayClient::new(&e, target);
        assert_eq!(client.preview(&service, &13), 39);
        assert_eq!(client.probe(&service, &17), 51);
        assert_eq!(client.reserve(&service, &0), (2, 5));
        assert_eq!(client.reserve(&service, &u32::MAX), (2, 8));
        assert!(client.retired(&service));
        assert_eq!(quotes.uses(), used);
        assert_eq!(client.reserve(&service, &4), (1, 0));
        assert_eq!(quotes.uses(), used + 1);
    }
}

#[path = "fallible/byte_gateway.rs"]
pub mod byte_gateway;

#[path = "fallible/page_gateway.rs"]
pub mod page_gateway;

// The peer supplies wire words without knowing the caller's private
// types. A committed counter and key expose repeated calls, early
// conversion of a page, and the two different rollback boundaries.
mod page_service {
    use soroban_sdk::{contract, contractimpl, Bytes, Env, Error, IntoVal, Val, Vec};

    #[contract]
    pub struct Pages;

    fn record(e: &Env, key: u32) {
        let state = e.storage().instance();
        let (total, _): (u32, u32) = state.get(&0u32).unwrap_or((0, 0));
        state.set(&0u32, &(total + 1, key));
    }

    #[contractimpl]
    impl Pages {
        pub fn pages(e: Env, key: u32) -> Result<Val, Error> {
            record(&e, key);
            let item = match key {
                0 => return Err(Error::from_contract_error(91)),
                1 => return Ok(Vec::<Val>::new(&e).to_val()),
                2 => return Ok(Val::TRUE.to_val()),
                3 => Bytes::from_slice(&e, &[1, 2, 3]).to_val(),
                4 => Val::TRUE.to_val(),
                _ => Bytes::from_slice(&e, &key.to_be_bytes()).to_val(),
            };
            Ok(Vec::from_array(&e, [item]).to_val())
        }

        pub fn label(e: Env, key: u32) -> Result<Val, Error> {
            record(&e, key);
            let short = Bytes::from_slice(&e, &[1, 2, 3]);
            match key {
                0 => Err(Error::from_contract_error(92)),
                1 => Ok(Val::VOID.to_val()),
                2 => Ok((12u32, Bytes::from_slice(&e, &[0x81, 0, 3, 0xf2])).into_val(&e)),
                3 => Ok((12u32, short).into_val(&e)),
                4 => Ok((false, short).into_val(&e)),
                _ => Ok(Val::TRUE.to_val()),
            }
        }

        pub fn observed(e: Env) -> (u32, u32) {
            e.storage().instance().get(&0u32).unwrap_or((0, 0))
        }
    }
}

#[test]
fn invocation_pages_check_members_lazily_and_keep_sparse_sdk_words() {
    use page_gateway::{PageGateway, PageGatewayClient};
    use page_service::{Pages, PagesClient};
    use soroban_sdk::{
        map,
        xdr::{ScErrorCode, ToXdr},
        Bytes, IntoVal, Val,
    };
    let source = include_str!("fallible/page_gateway.rs");
    let module = rattle_soroban::compile_unverified(source).unwrap();
    let optimized =
        std::env::var_os("RATTLE_PAGE_GATEWAY_WASM").map(|path| std::fs::read(path).unwrap());
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let callers = [
        ("native", e.register(PageGateway, ())),
        ("direct", e.register(module.wasm.as_slice(), ())),
    ];
    for (name, id) in callers.into_iter().chain(
        optimized
            .as_deref()
            .map(|bytes| ("optimized", e.register(bytes, ()))),
    ) {
        let service = e.register(Pages, ());
        let peer = PagesClient::new(&e, &service);
        let client = PageGatewayClient::new(&e, &id);
        let good = 0x8100_03f2u32;
        let wrong_size = ScErrorCode::UnexpectedSize as u32;
        let wrong_type = ScErrorCode::UnexpectedType as u32;
        assert_eq!(client.first(&service, &good), good, "{name}");
        assert_eq!(peer.observed(), (1, good), "{name}");
        // An SDK Vec only checks its own tag when the call returns.
        assert_eq!(client.count(&service, &3), 1, "{name}");
        assert_eq!(peer.observed(), (2, 3), "{name}");
        assert!(client.try_first(&service, &3).is_err(), "{name}");
        assert!(client.try_count(&service, &2).is_err(), "{name}");
        assert_eq!(peer.observed(), (2, 3), "{name} caller rollback");
        let mut total = 2u32;
        for (key, expected) in [
            (good, (0, good)),
            (1, (1, 0)),
            (2, (3, 0)),
            (3, (2, wrong_size)),
            (4, (2, wrong_type)),
        ] {
            assert_eq!(
                client.checked(&service, &key),
                expected,
                "{name} page {key}"
            );
            total += 1;
            assert_eq!(peer.observed(), (total, key), "{name}");
        }
        assert_eq!(client.checked(&service, &0), (4, 91), "{name}");
        assert_eq!(peer.observed(), (total, 4), "{name} callee rollback");
        for (key, expected) in [
            (1, (1, 0)),
            (2, (12, good)),
            (3, (2, wrong_size)),
            // A failed first field precedes the later length failure.
            (4, (2, wrong_type)),
            (5, (2, wrong_type)),
        ] {
            assert_eq!(client.label(&service, &key), expected, "{name} label {key}");
            total += 1;
            assert_eq!(peer.observed(), (total, key), "{name}");
        }
        assert_eq!(client.label(&service, &0), (3, 92), "{name}");
        assert_eq!(peer.observed(), (total, 5), "{name} failed label");

        for n in [0, good, u32::MAX] {
            let raw = Bytes::from_slice(&e, &n.to_be_bytes()).to_val();
            let void = Val::VOID.to_val();
            let err = Error::from_contract_error(81).to_val();
            let label: Val = (12u32, raw).into_val(&e);
            let row = vec![&e, raw].to_val();
            let (labels, pages, pending, finished, empty, code) = client.sparse(&n);
            assert_eq!(
                labels.to_xdr(&e),
                vec![&e, label, void].to_xdr(&e),
                "{name}"
            );
            assert_eq!(
                pages.to_xdr(&e),
                map![&e, (5u32, row), (6u32, void)].to_xdr(&e),
                "{name}"
            );
            assert_eq!(
                pending.to_xdr(&e),
                vec![&e, raw, err, void].to_xdr(&e),
                "{name}"
            );
            assert_eq!(
                finished.to_xdr(&e),
                map![&e, (5u32, raw), (6u32, void), (7u32, err)].to_xdr(&e),
                "{name}"
            );
            assert_eq!((empty, code), (true, 81), "{name}");
        }
    }
}

// This service uses the public SDK BytesN ABI and deliberately varies its
// Val response. Its saved key distinguishes a conversion failure in the
// caller from either contract aborting the enclosing transaction.
mod headers {
    use soroban_sdk::{contract, contractimpl, Bytes, BytesN, Env, Error, Map, Val, Vec};

    #[contract]
    pub struct Headers;

    #[contractimpl]
    impl Headers {
        pub fn group(
            e: Env,
            maybe: Option<BytesN<4>>,
            code: Result<BytesN<4>, Error>,
            label: (u32, BytesN<4>),
            rows: Map<u32, Vec<BytesN<4>>>,
        ) -> Vec<BytesN<4>> {
            let first = maybe.unwrap_or_else(|| BytesN::from_array(&e, &[0xff; 4]));
            let second =
                code.unwrap_or_else(|err| BytesN::from_array(&e, &err.get_code().to_be_bytes()));
            let last = rows.get_unchecked(label.0).get_unchecked(0);
            Vec::from_array(&e, [first, second, label.1, last])
        }
        pub fn read(e: Env, key: BytesN<4>) -> Result<Val, Error> {
            let n = u32::from_be_bytes(key.to_array());
            e.storage().instance().set(&1u32, &n);
            match n {
                0 => Err(Error::from_contract_error(91)),
                1 => Ok(Bytes::from_slice(&e, &[1, 2, 3]).to_val()),
                2 => Ok(Val::from_u32(2).to_val()),
                4 => Ok(Val::VOID.to_val()),
                _ => Ok(key.to_val()),
            }
        }
        pub fn last(e: Env) -> u32 {
            e.storage().instance().get(&1u32).unwrap_or(0)
        }
    }
}

#[test]
fn byte_clients_forward_exact_keys_and_keep_size_type_and_remote_errors_separate() {
    use byte_gateway::{ByteGateway, ByteGatewayClient};
    use headers::{Headers, HeadersClient};
    use soroban_sdk::xdr::ScErrorCode;
    let source = concat!("#![no_std]\n", include_str!("fallible/byte_gateway.rs"));
    let module = rattle_soroban::compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let native = e.register(ByteGateway, ());
    let wasm = e.register(module.wasm.as_slice(), ());
    for target in [&native, &wasm] {
        let service = e.register(Headers, ());
        let headers = HeadersClient::new(&e, &service);
        let caller = ByteGatewayClient::new(&e, target);
        let good = 0x8100_03f2;
        assert_eq!(
            caller.grouped(&service, &good, &true),
            (good, 0x01020304, 0x07070707, 0x04030201)
        );
        assert_eq!(
            caller.grouped(&service, &0, &true),
            (0, 0x01020304, 0x07070707, 0x04030201)
        );
        assert_eq!(
            caller.grouped(&service, &good, &false),
            (u32::MAX, 91, 0x07070707, 0x04030201)
        );
        assert_eq!(caller.load(&service, &good), good);
        assert_eq!(headers.last(), good);
        assert_eq!(caller.checked(&service, &3), (0, 3));
        assert_eq!(headers.last(), 3);
        for (key, code) in [
            (1, ScErrorCode::UnexpectedSize),
            (2, ScErrorCode::UnexpectedType),
        ] {
            let previous = headers.last();
            assert!(caller.try_load(&service, &key).is_err());
            assert_eq!(headers.last(), previous);
            assert_eq!(caller.checked(&service, &key), (1, code as u32));
            assert_eq!(headers.last(), key);
        }
        assert_eq!(caller.checked(&service, &0), (2, 91));
        assert_eq!(headers.last(), 2);
    }
}

#[path = "fallible/borrowed_gateway.rs"]
pub mod borrowed_gateway;

// The service only knows the SDK String and Bytes wire types. Its
// counter and snapshot catch extra calls, swapped tags and lost offsets.
mod archive_service {
    use soroban_sdk::{contract, contractimpl, Bytes, Env, String};

    #[contract]
    pub struct ArchiveService;

    #[contractimpl]
    impl ArchiveService {
        pub fn put(e: Env, label: String, data: Bytes) -> u32 {
            let store = e.storage().instance();
            let n = store.get::<_, u32>(&0u32).unwrap_or(0) + 1;
            store.set(&0u32, &n);
            store.set(&1u32, &(label, data));
            n
        }

        pub fn saved(e: Env) -> (String, Bytes) {
            e.storage().instance().get(&1u32).unwrap()
        }
    }
}

#[test]
fn generated_clients_forward_only_the_borrowed_windows_once_with_the_correct_wire_tags() {
    use archive_service::{ArchiveService, ArchiveServiceClient};
    use borrowed_gateway::{BorrowedGateway, BorrowedGatewayClient};
    use soroban_sdk::{Bytes, String};
    let source = concat!("#![no_std]\n", include_str!("fallible/borrowed_gateway.rs"));
    let module = rattle_soroban::compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let native = e.register(BorrowedGateway, ());
    let wasm = e.register(module.wasm.as_slice(), ());
    for target in [&native, &wasm] {
        let service = e.register(ArchiveService, ());
        let archive = ArchiveServiceClient::new(&e, &service);
        let caller = BorrowedGatewayClient::new(&e, target);
        let expected =
            |label: &str, bytes: &[u8]| (String::from_str(&e, label), Bytes::from_slice(&e, bytes));
        assert_eq!(caller.send(&service), 1);
        assert_eq!(archive.saved(), expected("abc", b"123"));
        assert_eq!(caller.window(&service, &0x0180_00ff), 2);
        assert_eq!(archive.saved(), expected("é✓", &[0x80, 0]));
        assert_eq!(caller.empty(&service), 3);
        assert_eq!(archive.saved(), expected("", &[]));
    }
}

#[path = "fallible/optional_gateway.rs"]
pub mod optional_gateway;

#[test]
fn optional_array_clients_and_env_invocations_agree_on_void_bytes_and_rollback() {
    use headers::{Headers, HeadersClient};
    use optional_gateway::{OptionalGateway, OptionalGatewayClient};
    use soroban_sdk::xdr::ScErrorCode;
    let source = concat!("#![no_std]\n", include_str!("fallible/optional_gateway.rs"));
    let module = rattle_soroban::compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let native = e.register(OptionalGateway, ());
    let wasm = e.register(module.wasm.as_slice(), ());
    for target in [&native, &wasm] {
        let caller = OptionalGatewayClient::new(&e, target);
        for dynamic in [false, true] {
            let service = e.register(Headers, ());
            let headers = HeadersClient::new(&e, &service);
            let good = 0x9100_00fe;
            assert_eq!(caller.load(&service, &good, &dynamic), Some(good));
            assert_eq!(headers.last(), good);
            assert_eq!(caller.load(&service, &4, &dynamic), None);
            assert_eq!(headers.last(), 4);
            assert_eq!(caller.checked(&service, &good, &dynamic), (0, good));
            assert_eq!(headers.last(), good);
            assert_eq!(caller.checked(&service, &4, &dynamic), (1, 0));
            assert_eq!(headers.last(), 4);
            for (key, code) in [
                (1, ScErrorCode::UnexpectedSize),
                (2, ScErrorCode::UnexpectedType),
            ] {
                // The ordinary conversion traps and rolls back the
                // write. A handled bad reply leaves the write intact.
                let previous = headers.last();
                assert!(caller.try_load(&service, &key, &dynamic).is_err());
                assert_eq!(headers.last(), previous);
                assert_eq!(caller.checked(&service, &key, &dynamic), (2, code as u32));
                assert_eq!(headers.last(), key);
            }
            assert_eq!(caller.checked(&service, &0, &dynamic), (3, 91));
            assert_eq!(headers.last(), 2);
        }
    }
}
