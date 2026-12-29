//! Event handles carry their declaration and borrow mode through private
//! calls. Only SDK traits impose the SDK's receiver requirements.
use crate::{error, model, rejected};

#[test]
fn a_typed_event_needs_a_named_capture_and_lifetime_arguments() {
    let source = r#"
        #[contractevent] struct Sample<'a> { value:&'a u32 }
        #[contractimpl] impl Test {
            pub fn post(e:Env, n:u32) emits { Sample(n) } {
                let item:Sample<'_> = Sample { value:&n };
                item.publish(&e);
            }
        }"#;
    model(source);
    for invalid in ["Sample<u32>", "Sample<'_, '_>"] {
        let why = error(&source.replace("Sample<'_>", invalid));
        assert!(
            why.contains("expected 1 lifetime arguments for Sample"),
            "{invalid}: {why}"
        );
    }

    // Each case reaches a different boundary: the handle has another
    // kind, the initializer is an ordinary value, or no name is bound.
    for binding in [
        "let item:Sample<'_> = e.storage();",
        "let item:Sample<'_> = n;",
        "let _:Sample<'_> = Sample { value:&n };",
    ] {
        let invalid = source
            .replace("let item:Sample<'_> = Sample { value:&n };", binding)
            .replace("item.publish(&e);", "");
        let why = error(&invalid);
        assert!(
            why.contains("expected a matching Sample event binding"),
            "{binding}: {why}"
        );
    }
}

#[test]
fn a_unit_event_with_no_capture_slots_still_publishes_in_a_helper() {
    let source = r#"
        #[contractevent(data_format="single-value")] struct Halted;
        fn announce(e:&Env, signal:Halted) { signal.publish(e); }
        #[contractimpl] impl Test {
            pub fn stop(e:Env) emits { Halted() } {
                let event = Halted;
                announce(&e, event);
            }
        }"#;
    model(source);
    let silent = source.replace("signal.publish(e);", "");
    assert!(rejected(&silent).contains("emits"));
    let why = error(&silent.replace("signal:Halted", "_:Halted"));
    assert!(why.contains("give an owned SDK handle a name"), "{why}");
}

#[test]
fn dot_dispatch_to_a_local_event_trait_keeps_its_ordinary_argument() {
    let source = r#"
        trait Event { fn publish(&self, amount:u32)->u32; }
        struct Charge(u32);
        impl Event for Charge {
            fn publish(&self, amount:u32)->u32 { self.0 + amount }
        }
        #[contractimpl] impl Test {
            pub fn apply(n:u32)->u32 reads {} ensures { result == n } {
                let charge=Charge(0);
                charge.publish(n)
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("result == n", "result != n")).contains("ensures"));
}

#[test]
fn copying_a_borrowed_codec_requires_copy_payloads_even_in_unused_variants() {
    let source = r#"
        use core::num::{Wrapping,Saturating,NonZeroU32};
        use soroban_sdk::xdr::ToXdr;
        #[derive(Clone,Copy)]
        enum Packet { Empty, Values(Wrapping<u32>, Saturating<u32>, NonZeroU32) }
        impl ToXdr for Packet {
            fn to_xdr(self, e:&Env)->Bytes { Bytes::new(e) }
        }
        #[contractimpl] impl Test {
            pub fn sizes(e:Env)->(u32,u32) reads {} ensures { result.0 == 0 && result.1 == 0 } {
                let packet=Packet::Empty;
                let view=&packet;
                (view.to_xdr(&e).len(), view.to_xdr(&e).len())
            }
        }"#;
    model(source);
    // A pointer-sized optional owner cannot be copied from a shared borrow.
    let boxed = source
        .replace("use core::num", "extern crate alloc; use core::num")
        .replace("NonZeroU32) }", "Option<alloc::boxed::Box<u32>>) }");
    let why = error(&boxed);
    assert!(
        why.contains("Copy ToXdr receiver") && why.contains("Boxed"),
        "{why}"
    );
}
