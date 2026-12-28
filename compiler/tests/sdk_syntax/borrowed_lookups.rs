//! Resolve the owner and item of Borrow independently. A Vec lookup can
//! borrow its search key, but the key expression must still run once.
use crate::{error, model, rejected};

const KEY: &str = r#"
    use core::borrow::Borrow;
    struct Key(u32);
    impl Borrow<u32> for Key {
        fn borrow(&self) -> &u32 { &self.0 }
    }
"#;

#[test]
fn inferred_borrow_item_comes_from_the_shared_result_type() {
    let body = KEY.to_owned()
        + r#"
        #[contractimpl] impl Test {
            pub fn value(n:u32) -> u32 reads {} ensures {result == n} {
                let key = Key(n);
                let item:&u32 = Borrow::<_>::borrow(&key);
                *item
            }
        }"#;
    model(&body);
    assert!(rejected(&body.replace("result == n", "result != n")).contains("ensures"));
    let message = error(&body.replace("item:&u32", "item:&u64"));
    assert!(
        message.contains("no SDK borrow") && message.contains("U64"),
        "{message}"
    );
}

#[test]
fn lookup_checks_the_whole_block_even_when_its_tail_names_a_wrapper() {
    let body = KEY.to_owned()
        + r#"
        #[contractimpl] impl Test {
            pub fn find(items:Vec<u32>, n:u32) -> (bool,u32)
                reads {} ensures {result.1 == 1}
            {
                let mut calls = 0u32;
                let found = items.contains({calls += 1; Key(n)});
                (found, calls)
            }
        }"#;
    model(&body);
    // A direct element lookup still uses the SDK argument rules even
    // when a private Borrow implementation is available in this module.
    model(&body.replace("Key(n)", "n"));
    assert!(rejected(&body.replace("result.1 == 1", "result.1 == 2")).contains("ensures"));
    // A statement-ending semicolon leaves a unit argument. A malformed
    // constructor still needs to check the type of its own field.
    for (tail, actual) in [("Key(n);", "Void"), ("Key(true)", "Bool")] {
        let message = error(&body.replace("Key(n)", tail));
        assert!(
            message.contains("U32") && message.contains(actual),
            "{tail}: {message}"
        );
    }
}

#[test]
fn byte_view_can_be_constrained_by_a_later_binding_but_takes_no_argument() {
    let body = r#"
        use core::borrow::Borrow;
        #[contractimpl] impl Test {
            pub fn bytes(raw:BytesN<4>) -> Bytes
                reads {} ensures {result == raw.to_bytes()}
            {
                let view = raw.borrow();
                let bytes:&Bytes = view;
                bytes.clone()
            }
        }"#;
    model(body);
    let message = error(&body.replace("raw.borrow()", "raw.borrow(&raw)"));
    assert!(
        message.contains("borrow") && message.contains("BytesN"),
        "{message}"
    );
}

#[test]
fn a_codec_bound_on_the_item_does_not_supply_a_codec_for_its_error() {
    let body = r#"
        fn accepts<T:TryFromVal<Env,Val>>(e:&Env, raw:&Val) -> bool
            where <T as TryFromVal<Env,Val>>::Error:core::fmt::Debug {
            T::try_from_val(e,raw).is_ok()
        }
        #[contractimpl] impl Test {
            pub fn validate(e:Env,n:u32) -> bool reads {} ensures {result} {
                let raw:Val = n.into_val(&e);
                accepts::<u32>(&e,&raw)
            }
        }"#;
    model(body);
    let invalid = body.replace(
        "<T as TryFromVal<Env,Val>>::Error",
        "<<T as TryFromVal<Env,Val>>::Error as TryFromVal<Env,Val>>::Error",
    );
    let message = error(&invalid);
    assert!(message.contains("associated error"), "{message}");
}
