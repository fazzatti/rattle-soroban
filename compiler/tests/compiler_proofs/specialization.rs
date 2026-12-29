//! Universally check lexical resolution and monomorphization on actual
//! kernels. Compare each export to an equation over arbitrary wire words.
use super::*;

fn check(bytes: &[u8], name: &str, args: &[BV], expected: BV, valid: Bool) {
    let actual = Module::parse(bytes).run(name, args);
    unsat(
        name,
        inequivalence(
            actual,
            Outcome {
                word: expected,
                trap: valid.not(),
            },
        ),
    );
}

#[test]
fn a_dereferenced_generic_box_write_preserves_the_wire_word_and_rejects_bad_tags() {
    let bytes = artifact(
        r#"#![no_std]
        extern crate alloc;
        use alloc::boxed::Box;
        use soroban_sdk::{contract,contractimpl};
        fn replace<T>(target:&mut Box<T>, value:T) { **target = value; }
        #[contract]pub struct Vault;
        #[contractimpl]impl Vault {
            pub fn higher(a:u32,b:u32)->u32 reads {} {
                let mut v = Box::new(a);
                if b > *v { replace(&mut v, b); }
                *v
            }
        }"#,
    );
    let a = BV::new_const("a", 64);
    let b = BV::new_const("b", 64);
    let valid = Bool::and(&[a.extract(31, 0).eq(u32v(4)), b.extract(31, 0).eq(u32v(4))]);
    let replace = b.extract(63, 32).bvugt(a.extract(63, 32));
    check(
        &bytes,
        "higher",
        &[a.clone(), b.clone()],
        replace.ite(&b, &a),
        valid,
    );
}

#[test]
fn specialized_comparison_does_not_share_signedness_or_confuse_same_named_helpers() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl};
        mod bids{pub fn best<T:Ord>(left:T,right:T)->T{left.max(right)}}
        mod asks{pub fn best<T:Ord>(left:T,right:T)->T{left.min(right)}}
        use crate::bids::best as bid;
        use crate::asks::best as ask;
        #[contract]pub struct Book;
        #[contractimpl] impl Book{
            pub fn ibid(a:i32,b:i32)->i32 reads {} {bid(a,b)}
            pub fn iask(a:i32,b:i32)->i32 reads {} {ask(a,b)}
            pub fn ubid(a:u32,b:u32)->u32 reads {} {bid::<u32>(a,b)}
            pub fn uask(a:u32,b:u32)->u32 reads {} {ask::<_>(a,b)}
        }
    "#,
    );
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let a = x.extract(63, 32);
    let b = y.extract(63, 32);
    for (name, tag, test) in [
        ("ibid", 5, a.bvsgt(&b)),
        ("iask", 5, a.bvslt(&b)),
        ("ubid", 4, a.bvugt(&b)),
        ("uask", 4, a.bvult(&b)),
    ] {
        let valid = Bool::and(&[
            x.extract(31, 0).eq(u32v(tag)),
            y.extract(31, 0).eq(u32v(tag)),
        ]);
        check(
            &bytes,
            name,
            &[x.clone(), y.clone()],
            test.ite(&x, &y),
            valid,
        );
    }
}

#[test]
fn inherited_bodies_see_the_override_and_const_instances_remain_distinct() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,contracttrait};
        fn cap<const MAX:u32>(n:u32)->u32{n.min(MAX)}
        #[contracttrait] pub trait Limit{
            fn limit(n:u32)->u32 {n}
            fn spare(n:u32)->u32 reads {} {cap::<100>(n)-Self::limit(n)}
        }
        #[contract]pub struct Policy;
        #[contractimpl(contracttrait)]impl Limit for Policy{
            fn limit(n:u32)->u32 reads {} {cap::<7>(n)}
        }
    "#,
    );
    let word_in = BV::new_const("n", 64);
    let n = word_in.extract(63, 32);
    let ok = word_in.extract(31, 0).eq(u32v(4));
    let capped = |v| n.bvult(u32v(v)).ite(&n, &u32v(v));
    check(
        &bytes,
        "limit",
        std::slice::from_ref(&word_in),
        capped(7).concat(u32v(4)),
        ok.clone(),
    );
    check(
        &bytes,
        "spare",
        &[word_in],
        capped(100).bvsub(capped(7)).concat(u32v(4)),
        ok,
    );
}

#[test]
fn repeated_arguments_keep_their_own_scope_and_definition_site_reads() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract, contractimpl};
        macro_rules! caps {
            ($($which:ident => $bound:literal),+) => {
                $(fn $which(x:u32)->u32 {x.min($bound)})+
            };
        }
        caps!(tiny => 5, normal => 700);
        macro_rules! total {
            ($($part:expr),+) => {{
                let mut sum=0u32;
                $(sum=sum.saturating_add($part);)+
                sum
            }};
        }
        #[contract]pub struct Fees;
        #[contractimpl]impl Fees{
            pub fn charge(sum:u32,extra:u32)->u32 reads {} {
                total!(tiny(extra),sum,normal(extra))
            }
            pub fn capture(sum:u32,extra:u32)->u32 reads {} {
                let fee=sum;
                macro_rules! initial { () => {fee}; }
                let fee=extra;
                initial!().wrapping_sub(fee)
            }
        }"#,
    );
    let args = ["sum", "extra"].map(|k| BV::new_const(k, 64));
    let valid = Bool::and(&args.each_ref().map(|v| v.extract(31, 0).eq(u32v(4))));
    let a = args[0].extract(63, 32);
    let b = args[1].extract(63, 32);
    let cap = |n| b.bvule(u32v(n)).ite(&b, &u32v(n)).zero_ext(2);
    // An independent wide expression saturates just once at the end.
    let sum = a.zero_ext(2).bvadd(cap(5)).bvadd(cap(700));
    let max = u32v(u32::MAX);
    let due = sum.bvugt(max.zero_ext(2)).ite(&max, &sum.extract(31, 0));
    check(&bytes, "charge", &args, due.concat(u32v(4)), valid.clone());
    check(&bytes, "capture", &args, a.bvsub(b).concat(u32v(4)), valid);
}

#[test]
fn an_early_exit_in_a_receiver_keeps_preceding_writes_and_skips_the_rest() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl};
        struct Meter { available:u32, attempted:u32 }
        impl Meter {
            fn spend(&mut self,n:u32)->Option<u32>{
                self.attempted+=1;
                self.available=self.available.checked_sub(n)?;
                self.attempted+=1;
                Some(self.available)
            }
        }
        struct Units(u32);
        impl Units {
            fn spend(&mut self,n:u32) {self.0=self.0.saturating_sub(n);}
        }
        #[contract]pub struct Fees;
        #[contractimpl]impl Fees{
            pub fn balance(value:u32,n:u32)->u32 reads {} {
                let mut m=Meter{attempted:0,available:value};
                let _=m.spend(n);
                m.available
            }
            pub fn attempts(value:u32,n:u32)->u32 reads {} {
                let mut m=Meter{attempted:0,available:value};
                let _=m.spend(n);
                m.attempted
            }
            pub fn units(value:u32,n:u32)->u32 reads {} {
                let mut m=Units(value);
                m.spend(n);
                m.0
            }
        }"#,
    );
    let args = ["value", "n"].map(|k| BV::new_const(k, 64));
    let valid = Bool::and(&args.each_ref().map(|v| v.extract(31, 0).eq(u32v(4))));
    let value = args[0].extract(63, 32);
    let n = args[1].extract(63, 32);
    let ok = n.bvule(&value);
    let diff = value.bvsub(&n);
    for (name, expected) in [
        ("balance", ok.ite(&diff, &value)),
        ("attempts", ok.ite(&u32v(2), &u32v(1))),
        ("units", ok.ite(&diff, &u32v(0))),
    ] {
        check(&bytes, name, &args, expected.concat(u32v(4)), valid.clone());
    }
}

#[test]
fn generic_private_records_preserve_their_ordering_and_both_fields() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract, contractimpl};
        struct Extremes<T>{ low:T, high:T }
        impl<T:Copy+Ord> Extremes<T>{
            fn include(&mut self, value:T){
                self.high=self.high.max(value);
                self.low=self.low.min(value);
            }
        }
        #[contract]pub struct Bounds;
        #[contractimpl]impl Bounds{
            pub fn high_signed(a:i32,b:i32)->i32 reads {} {
                let mut e=Extremes{high:a,low:a};
                e.include(b);
                e.high
            }
            pub fn low_signed(a:i32,b:i32)->i32 reads {} {
                let mut e=Extremes{low:a,high:a};
                e.include(b);
                e.low
            }
            pub fn high_unsigned(a:u32,b:u32)->u32 reads {} {
                let mut e=Extremes::<u32>{high:a,low:a};
                e.include(b);
                e.high
            }
            pub fn low_unsigned(a:u32,b:u32)->u32 reads {} {
                let mut e=Extremes::<u32>{low:a,high:a};
                e.include(b);
                e.low
            }
        }"#,
    );
    let args = ["first", "second"].map(|k| BV::new_const(k, 64));
    let a = args[0].extract(63, 32);
    let b = args[1].extract(63, 32);
    for (name, tag, choose_first) in [
        ("high_signed", 5, a.bvsgt(&b)),
        ("low_signed", 5, a.bvslt(&b)),
        ("high_unsigned", 4, a.bvugt(&b)),
        ("low_unsigned", 4, a.bvult(&b)),
    ] {
        let valid = Bool::and(&args.each_ref().map(|v| v.extract(31, 0).eq(u32v(tag))));
        // Parsing with no allowed imports also checks scalar replacement.
        check(
            &bytes,
            name,
            &args,
            choose_first.ite(&args[0], &args[1]),
            valid,
        );
    }
}

#[test]
fn private_trait_impls_preserve_capped_mutation_and_tag_checks() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract, contractimpl};
        trait Policy {
            fn debit(&mut self,amount:u32);
            fn limit()->u32 {10}
            fn spend(&mut self,n:u32){self.debit(n.min(Self::limit()));}
        }
        struct Balance(u32);
        struct Reserve{remaining:u32}
        impl Policy for Balance {
            fn debit(&mut self,amount:u32){self.0=self.0.saturating_sub(amount);}
        }
        impl Policy for Reserve {
            fn limit()->u32 {3}
            fn debit(&mut self,amount:u32){self.remaining=self.remaining.saturating_sub(amount);}
        }
        fn apply<T:Policy>(account:&mut T,n:u32){account.spend(n)}
        #[contract]pub struct Fees;
        #[contractimpl]impl Fees{
            pub fn balance(value:u32,n:u32)->u32 reads {} {
                let mut b=Balance(value);
                apply(&mut b,n);
                b.0
            }
            pub fn reserve(value:u32,n:u32)->u32 reads {} {
                let mut b=Reserve{remaining:value};
                apply(&mut b,n);
                b.remaining
            }
        }"#,
    );
    let args = ["available", "requested"].map(|k| BV::new_const(k, 64));
    let valid = Bool::and(&args.each_ref().map(|v| v.extract(31, 0).eq(u32v(4))));
    let start = args[0].extract(63, 32);
    let requested = args[1].extract(63, 32);
    for (name, limit) in [("balance", 10), ("reserve", 3)] {
        // Independently cap both by the policy and by available funds.
        let cap = start.bvult(u32v(limit)).ite(&start, &u32v(limit));
        let paid = requested.bvult(&cap).ite(&requested, &cap);
        let expected = start.bvsub(paid).concat(u32v(4));
        check(&bytes, name, &args, expected, valid.clone());
    }
}

#[test]
fn local_fieldless_discriminants_match_and_cast_without_host_calls() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract, contractimpl};
        #[repr(u32)] enum State {Dormant=0, Live=4294967294, Locked}
        impl State {
            fn from(code:u32)->Self{
                match code {0=>Self::Dormant,1=>Self::Live,_=>Self::Locked}
            }
        }
        #[contract]pub struct States;
        #[contractimpl]impl States{
            pub fn number(code:u32)->u32 reads {} {
                State::from(code) as u32
            }
            pub fn choose(code:u32)->u32 reads {} {
                match State::from(code) {
                    State::Dormant=>12, State::Live=>7, State::Locked=>4
                }
            }
        }"#,
    );
    let input = BV::new_const("code", 64);
    let valid = input.extract(31, 0).eq(u32v(4));
    let code = input.extract(63, 32);
    for (name, [a, b, c]) in [
        ("number", [0, u32::MAX - 1, u32::MAX]),
        ("choose", [12, 7, 4]),
    ] {
        let other = code.eq(u32v(1)).ite(&u32v(b), &u32v(c));
        let value = code.eq(u32v(0)).ite(&u32v(a), &other);
        check(
            &bytes,
            name,
            std::slice::from_ref(&input),
            value.concat(u32v(4)),
            valid.clone(),
        );
    }
}

#[test]
fn local_enum_projection_checks_the_tag_before_reading_its_declared_field() {
    use wasm::Reply;
    let source = r#"#![no_std]
        use soroban_sdk::{contract, contractimpl};
        enum Choice { None, Pair{first:u32,second:u32} }
        #[contract]pub struct Test;
        #[contractimpl]impl Test{
            pub fn select(a:u32,b:u32)->u32 reads {} {
                let v=Choice::Pair{second:b,first:a};
                match v {Choice::Pair{second,..}=>second, _=>0}
            }
        }"#;
    let [a, b] = ["first", "second"].map(|id| BV::new_const(id, 64));
    let valid = Bool::and(&[a.extract(31, 0).eq(u32v(4)), b.extract(31, 0).eq(u32v(4))]);
    let args = [a.clone(), b.clone()];
    check(&artifact(source), "select", &args, b.clone(), valid.clone());
    let registers = memory_artifact(source);
    unsat(
        "private enum register projection",
        inequivalence(
            Module::registers(&registers, &[], 3).run("select", &args),
            Outcome {
                word: b.clone(),
                trap: valid.not(),
            },
        ),
    );

    // An optional value in the same component preserves the SDK path.
    // Check its host-supplied discriminant independently of the local case.
    let bytes = artifact(&source.replace("let v=", "let a=Some(a).unwrap(); let v="));
    let module = Module::with_imports(&bytes, &[("v", "1", 2), ("v", "g", 2)]);
    let [create, discriminant, field] =
        ["creation fails", "tag fails", "field fails"].map(Bool::new_const);
    let row = BV::new_const("row", 32).concat(u32v(75));
    let tag = BV::new_const("returned tag", 64);
    let num = |v| u32v(v).concat(u32v(4));
    let (actual, events) = module.scripted(
        "select",
        &[a.clone(), b.clone()],
        &[
            Reply {
                import: 1,
                word: row.clone(),
                trap: create.clone(),
            },
            Reply {
                import: 0,
                word: tag.clone(),
                trap: discriminant.clone(),
            },
            Reply {
                import: 0,
                word: b.clone(),
                trap: field.clone(),
            },
        ],
    );
    let created = Bool::and(&[valid.clone(), create.not()]);
    let tagged = Bool::and(&[
        created.clone(),
        discriminant.not(),
        tag.extract(31, 0).eq(u32v(4)),
    ]);
    let pair = Bool::and(&[tagged.clone(), tag.eq(num(1))]);
    let expected = Outcome {
        word: pair.ite(&b, &num(0)),
        trap: Bool::or(&[tagged.not(), Bool::and(&[pair.clone(), field])]),
    };
    // Check the exact memory written by Wasm and every host argument.
    // Failed calls prevent all later reads, including on bad input tags.
    let mut wrong = vec![inequivalence(actual, expected)];
    assert_eq!(events.len(), 3);
    let packed = Bool::or(&[
        events[0].word_at(0).ne(num(1)),
        events[0].word_at(8).ne(a),
        events[0].word_at(16).ne(b),
    ]);
    wrong.push(Bool::and(&[valid.clone(), packed]));
    for (event, (enabled, first, second)) in events.iter().zip([
        (valid, num(0), num(3)),
        (created, row.clone(), num(0)),
        (pair, row, num(2)),
    ]) {
        wrong.push(enabled.xor(&event.enabled));
        wrong.push(Bool::and(&[
            enabled,
            Bool::or(&[event.args[0].ne(first), event.args[1].ne(second)]),
        ]));
    }
    unsat("private enum payload order", Bool::or(&wrong));
}

#[test]
fn a_named_mutable_option_retains_none_and_replaces_exactly_the_present_word() {
    let bytes = compile(
        "input:Option<u32>,next:u32",
        "Option<u32>",
        r#"
            let mut saved = input;
            let pending = saved.as_mut();
            if let Some(value) = pending { *value = next; }
            saved
        "#,
    );
    let x = BV::new_const("before", 64);
    let y = BV::new_const("next", 64);
    let missing = x.eq(word(2));
    let valid = Bool::and(&[
        Bool::or(&[missing.clone(), x.extract(31, 0).eq(u32v(4))]),
        y.extract(31, 0).eq(u32v(4)),
    ]);
    check(
        &bytes,
        "run",
        &[x, y.clone()],
        missing.ite(&word(2), &y),
        valid,
    );
}

#[test]
fn a_private_associated_type_specializes_to_the_exact_wire_word() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl};
        enum Policy { Fixed, Metered }
        trait Rate {
            type Value;
            fn price(self, value:Self::Value)->Self::Value;
        }
        impl Rate for Policy {
            type Value=u32;
            fn price(self, value:u32)->Self::Value {
                match self {Self::Fixed=>5,Self::Metered=>value}
            }
        }
        fn quote<T:Rate<Value=u32>>(policy:T,units:u32)->T::Value{
            policy.price(units)
        }
        #[contract]pub struct Billing;
        #[contractimpl]impl Billing {
            pub fn charge(units:u32)->u32 reads {} {
                let policy=if units>5{Policy::Metered}else{Policy::Fixed};
                quote(policy,units)
            }
        }"#,
    );
    let x = BV::new_const("units", 64);
    let valid = x.extract(31, 0).eq(u32v(4));
    let metered = x.extract(63, 32).bvugt(u32v(5));
    let expected = metered.ite(&x, &u32v(5).concat(u32v(4)));
    check(&bytes, "charge", &[x], expected, valid);
}

#[test]
fn fn_once_arguments_copy_a_move_closure_environment_before_invocation() {
    // A shared frame would apply one then two, giving x+3 rather than x+2.
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl};
        fn preview(x:u32, f:impl FnOnce(u32)->u32)->u32 { f(x) }
        #[contract]pub struct Meter;
        #[contractimpl]impl Meter {
            pub fn run(balance:u32)->u32 reads {} {
                let mut step=0u32;
                let mut charge=move |value:u32| { step+=1; value.wrapping_add(step) };
                let next=preview(balance,charge);
                charge(next)
            }
        }"#,
    );
    let x = BV::new_const("balance", 64);
    let valid = x.extract(31, 0).eq(u32v(4));
    let expected = x.extract(63, 32).bvadd(u32v(2)).concat(u32v(4));
    check(&bytes, "run", &[x], expected, valid);
}

#[test]
fn forwarding_a_borrowed_callback_by_value_keeps_its_original_state() {
    let bytes = artifact(
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl};
        fn apply(x:u32, mut f:impl FnMut(u32)->u32)->u32 { f(x) }
        fn forward(x:u32, f:impl FnMut(u32)->u32)->u32 { apply(x,f) }
        #[contract]pub struct Meter;
        #[contractimpl]impl Meter {
            pub fn run(balance:u32)->u32 reads {} {
                let mut step=0u32;
                let mut charge=move |value:u32| { step+=1; value.wrapping_add(step) };
                let next=forward(balance,&mut charge);
                charge(next)
            }
        }"#,
    );
    let x = BV::new_const("balance", 64);
    let valid = x.extract(31, 0).eq(u32v(4));
    let expected = x.extract(63, 32).bvadd(u32v(3)).concat(u32v(4));
    check(&bytes, "run", &[x], expected, valid);
}

#[test]
fn a_pinned_box_and_its_relative_position_preserve_the_original_word() {
    let bytes = artifact(
        r#"#![no_std]
        extern crate alloc;
        use alloc::boxed::Box;
        use core::pin::Pin;
        use soroban_sdk::{contract,contractimpl};
        #[contract]pub struct Reserve;
        #[contractimpl]impl Reserve {
            pub fn settle(balance:u32,charge:u32)->u32 reads {} {
                let slot=Box::<u32>::new_uninit();
                let mut p=Box::into_pin(Box::write(slot,balance));
                p.set((*p).saturating_sub(charge));
                *Pin::into_inner(p)
            }
            pub fn detached(balance:u32)->bool reads {} {
                let p=Box::into_raw(Box::new(balance));
                !p.is_null() && p.wrapping_add(1).wrapping_sub(1)==p
            }
        }"#,
    );
    let a = BV::new_const("balance", 64);
    let b = BV::new_const("charge", 64);
    let valid_a = a.extract(31, 0).eq(u32v(4));
    let valid = Bool::and(&[valid_a.clone(), b.extract(31, 0).eq(u32v(4))]);
    let balance = a.extract(63, 32);
    let charge = b.extract(63, 32);
    let paid = balance
        .bvult(&charge)
        .ite(&u32v(0), &balance.bvsub(&charge));
    check(
        &bytes,
        "settle",
        &[a.clone(), b],
        paid.concat(u32v(4)),
        valid,
    );
    check(&bytes, "detached", &[a], word(1), valid_a);
}

#[test]
fn safe_boxed_scratch_access_requires_a_valid_wasm32_layout_and_a_live_cell() {
    let bytes = artifact(
        r#"#![no_std]
        extern crate alloc;
        use alloc::boxed::Box;
        use soroban_sdk::{contract,contractimpl};
        #[contract]pub struct Buffer;
        #[contractimpl]impl Buffer {
            pub fn run(len:u32,index:u32,value:u32)->u32 reads {} {
                let mut cells=Box::<[u32]>::new_uninit_slice(len as usize);
                *cells[index as usize].write(value)
            }
        }"#,
    );
    let length = BV::new_const("length", 64);
    let index = BV::new_const("index", 64);
    let value = BV::new_const("value", 64);
    let n = length.extract(63, 32);
    let valid = Bool::and(&[
        length.extract(31, 0).eq(u32v(4)),
        index.extract(31, 0).eq(u32v(4)),
        value.extract(31, 0).eq(u32v(4)),
        n.bvule(u32v((i32::MAX as u32) / 4)),
        index.extract(63, 32).bvult(&n),
    ]);
    check(&bytes, "run", &[length, index, value.clone()], value, valid);
}
