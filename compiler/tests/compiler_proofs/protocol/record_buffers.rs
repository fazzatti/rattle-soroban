//! Check the emitted decoder independently of its choice of scratch storage.
//! Each unpack supplies arbitrary words. Compare the full input descriptors,
//! all dense output bytes, the exact returned handle and both host failures.
use super::*;

fn echo(source: &str, fields_ok: impl FnOnce(&BV, &BV) -> Bool) -> Claim {
    let bytes = artifact(source);
    let mut module = Module::with_imports(&bytes, &[("m", "c", 4), ("m", "9", 3)]);
    let input = raw("sparse_record");
    let [mark, reply] = ["mark", "reply"].map(raw);
    module.map_pair(0, [mark.clone(), reply.clone()]);
    let mut t = Trace::new();
    t.require(tag(&input, 76));
    t.request(
        &Bool::from_bool(true),
        0,
        Arguments::Lookup(input.clone(), ["mark", "reply"]),
        word(2),
    );
    t.require(fields_ok(&mark, &reply));
    let record = t.record(1, &[("mark", mark), ("reply", reply)]);
    t.finish(&module, "echo", &[input], record)
}

#[test]
fn wire_fields_forward_every_word_including_void_and_arbitrary_error_tags() {
    // The static signature isolates wire validation from the SDK's private
    // Option and Result pairs. No successful input needs a guest-side copy.
    let source = r#"#![dialect(Rust)]
        #![soroban]
        #[contracttype] pub struct Note {
            pub mark:Option<Val>, pub reply:Result<Val,Error>,
        }
        #[contract] pub fn echo(input:Note)->Note reads {} { input }"#;
    echo(source, |_, _| Bool::from_bool(true)).prove("all Val words survive dense conversion");
}

#[test]
fn sparse_void_and_the_exact_declared_error_survive_but_no_invalid_tag_is_serialized() {
    let source = r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,contracttype,contracterror};
        #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
        pub enum Fault { Denied=3 }
        #[contracttype] pub struct Note {
            pub reply:Result<u32,Fault>, pub mark:Option<u32>,
        }
        #[contract] pub struct Kernel;
        #[contractimpl] impl Kernel {
            pub fn echo(input:Note)->Note reads {} { input }
        }"#;
    echo(source, |mark, reply| {
        Bool::and(&[
            Bool::or(&[tag(mark, 4), mark.eq(word(2))]),
            Bool::or(&[tag(reply, 4), reply.eq(word((3 << 32) | 3))]),
        ])
    })
    .prove("wire checks precede dense record encoding");
}

#[test]
fn identical_variant_layouts_reject_unknown_indices_and_malformed_fields_in_order() {
    let source = r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,contracttype};
        #[contracttype] pub enum Choice { Credit(u32, bool), Cash(u32, bool) }
        #[contract] pub struct Kernel;
        #[contractimpl] impl Kernel {
            pub fn echo(input:Choice)->Choice reads {} { input }
        }"#;
    let bytes = artifact(source);
    let module = Module::with_imports(&bytes, &[("v", "3", 1), ("v", "1", 2), ("b", "m", 3)]);
    let input = raw("union");
    let mut t = Trace::new();
    t.require(tag(&input, 75));
    let len = t.call(0, std::slice::from_ref(&input), raw("length"));
    t.require(len.ne(number(0)));
    let name = t.call(1, &[input.clone(), number(0)], raw("name"));
    t.require(Bool::or(&[
        name.bvand(word(255)).eq(word(14)),
        tag(&name, 74),
    ]));
    let index = t.request(
        &Bool::from_bool(true),
        2,
        Arguments::Lookup(name, ["Cash", "Credit"]),
        raw("symbol_index"),
    );
    // Use independent equalities, not the compiler's aligned-block mask.
    t.require(Bool::or(&[index.eq(number(0)), index.eq(number(1))]));
    // A short prefix still attempts the first read before the missing flag
    // is diagnosed. No read is allowed for an overlong vector.
    t.require(len.bvule(number(3)));
    t.require(len.bvugt(number(1)));
    let amount = t.call(1, &[input.clone(), number(1)], raw("amount"));
    t.require(tag(&amount, 4));
    t.require(len.bvugt(number(2)));
    let flag = t.call(1, &[input.clone(), number(2)], raw("flag"));
    t.require(flag.bvule(word(1)));
    t.finish(&module, "echo", std::slice::from_ref(&input), input.clone())
        .prove("union dispatch, malformed replies, short prefix reads and handle identity");
}
