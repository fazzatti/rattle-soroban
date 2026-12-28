//! Rust variants are distinct until the SDK converts them to a single Val.
use crate::{model, proof_error};

const NOTE: &str = r#"
    #[contracttype] pub struct Note {
        pub mark: Option<Val>,
        pub reply: Result<Val, Error>,
    }
    #[contract] struct Test;
"#;

fn checked_record(body: &str, before: &str, after: &str) {
    let source = format!("{NOTE}\n{body}");
    model(&source);
    let rejected = proof_error(&source.replace(before, after));
    assert!(rejected.contains("ensures"), "{rejected}");
}

#[test]
fn a_tuple_struct_keeps_some_void_until_an_explicit_sdk_conversion() {
    checked_record(
        r#"
        #[contracttype] pub struct Marker(pub Option<Val>);
        #[contractimpl] impl Test {
            pub fn check(e:Env)->bool reads {} ensures { result } {
                let local = Marker(Some(Val::VOID.to_val()));
                let raw:Val = local.into_val(&e);
                let decoded = Marker::from_val(&e, &raw);
                local.0.is_some() && decoded.0.is_none()
            }
        }"#,
        "local.0.is_some()",
        "local.0.is_none()",
    );
}

#[test]
fn a_variant_only_decodes_the_payload_selected_by_its_tag() {
    checked_record(
        r#"
        #[contracttype] pub enum Signal {
            Active(Option<Val>,Result<Val,Error>), Idle,
        }
        fn fresh(v:Val)->Signal {
            Signal::Active(Some(v),Ok(Error::from_contract_error(9).to_val()))
        }
        #[contractimpl] impl Test {
            pub fn check(e:Env, v:Val, active:bool)->bool reads {} ensures { result } {
                let value = if active { fresh(v) } else { Signal::Idle };
                let before = match &value {
                    Signal::Idle => !active,
                    Signal::Active(mark,reply) => active && mark.is_some() && reply.is_ok(),
                };
                let raw:Val = value.into_val(&e);
                let decoded = Signal::from_val(&e,&raw);
                let after = match decoded {
                    Signal::Active(mark,reply) => active && mark.is_none()==v.is_void() && reply.is_err(),
                    Signal::Idle => !active,
                };
                before && after
            }
        }"#,
        "reply.is_err()",
        "reply.is_ok()",
    );
}

#[test]
fn an_inferred_tuple_struct_conversion_checks_the_wire_layout() {
    checked_record(
        r#"
        #[contracttype] pub struct Marker(pub Option<Val>,pub u32);
        #[contractimpl] impl Test {
            pub fn check(e:Env, v:Val, n:u32)->bool reads {} ensures { result } {
                let local = Marker(Some(v),n);
                let raw:Val = local.into_val(&e);
                let decoded:Marker = raw.into_val(&e);
                let checked:Result<Marker,ConversionError> = raw.try_into_val(&e);
                let Marker(mark,num) = checked.unwrap();
                local.0.is_some() && decoded.0.is_none()==v.is_void()
                    && mark.is_none()==v.is_void() && decoded.1==n && num==n
            }
        }"#,
        "num==n",
        "num!=n",
    );
}

#[test]
fn a_stored_union_with_a_nested_tuple_only_loses_wire_sentinels() {
    checked_record(
        r#"
        #[contracttype] pub enum Entry { Record(Marker), Quit }
        #[contracttype] pub struct Marker(pub Note);
        fn observe(value:&Entry)->bool {
            match value {
                Entry::Record(Marker(note)) => note.mark.is_some() && note.reply.is_ok(),
                Entry::Quit => false,
            }
        }
        #[contractimpl] impl Test {
            pub fn check(e:Env, v:Val)->bool
                reads { instance[7u32] } modifies { instance[7u32] }
                ensures { result == v.is_void() }
            {
                let store = e.storage().instance();
                let local = Entry::Record(Marker(Note{mark:Some(v),reply:Ok(7u32.to_val())}));
                store.set(&7u32, &local);
                let loaded:Entry = store.get(&7u32).unwrap();
                observe(&local) && !observe(&loaded)
            }
        }"#,
        "!observe(&loaded)",
        "observe(&loaded)",
    );
}

#[test]
fn malformed_words_fail_before_their_tuple_or_union_fields_are_read() {
    checked_record(
        r#"
        #[contracttype] pub struct Marker(pub Option<Val>);
        #[contracttype] pub enum Packet { Value(Marker), Idle }
        #[contractimpl] impl Test {
            pub fn check(e:Env)->bool reads {} ensures { result } {
                let bad=Val::U32_ZERO.to_val();
                let marker:Result<Marker,ConversionError>=bad.try_into_val(&e);
                let packet:Result<Packet,ConversionError>=bad.try_into_val(&e);
                let note:Result<Note,ConversionError>=bad.try_into_val(&e);
                marker.is_err() && packet.is_err() && note.is_err()
            }
        }"#,
        "packet.is_err()",
        "packet.is_ok()",
    );
}

#[test]
fn a_private_struct_holds_a_contract_variant_by_value() {
    checked_record(
        r#"
        #[contracttype] pub enum Message { Present(Option<Val>), Empty }
        struct Holder(Message);
        #[contractimpl] impl Test {
            pub fn check(v:Val)->bool reads {} ensures { result } {
                let holder = Holder(Message::Present(Some(v)));
                match holder.0 {
                    Message::Present(item) => item.is_some(),
                    Message::Empty => false,
                }
            }
        }"#,
        "item.is_some()",
        "item.is_none()",
    );
}

#[test]
fn a_private_record_return_preserves_the_constructor_flags() {
    checked_record(
        r#"
        fn make(v:Val, w:Val)->Note { Note { mark:Some(v), reply:Ok(w) } }
        fn inspect(x:&Note)->bool { x.mark.is_some() && x.reply.is_ok() }
        #[contractimpl] impl Test {
            pub fn check(v:Val, w:Val)->bool ensures { result } {
                let note = make(v,w);
                inspect(&note)
            }
        }"#,
        "x.reply.is_ok()",
        "x.reply.is_err()",
    );
}

#[test]
fn a_typed_missing_value_keeps_its_local_fallback_tag() {
    let source = r#"
        #[contract] struct Test;
        #[contractimpl] impl Test {
            pub fn absent(e:Env, v:Val, w:Val)->bool
                reads { instance[7u32], persistent[8u32] }
                modifies { instance[7u32], persistent[8u32] }
                ensures { result }
            {
                let s=e.storage().instance();
                let p=e.storage().persistent();
                s.remove(&7u32);
                p.remove(&8u32);
                let a=s.get::<_,Option<Val>>(&7u32).unwrap_or(Some(v));
                let b=p.get::<_,Result<Val,Error>>(&8u32).unwrap_or(Ok(w));
                a.is_some() && b.is_ok()
            }
        }"#;
    model(source);
    let err = proof_error(&source.replace("b.is_ok()", "b.is_err()"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn a_missing_record_uses_the_local_default_without_serializing_its_fields() {
    checked_record(
        r#"
        #[contractimpl] impl Test {
            pub fn absent(e:Env, v:Val, w:Val)->bool
                reads { instance[7u32] }
                modifies { instance[7u32] }
                ensures { result }
            {
                let s=e.storage().instance();
                s.remove(&7u32);
                let empty=Note { mark:None, reply:Err(Error::from_contract_error(7)) };
                let selected=s.get(&7u32).unwrap_or(empty);
                let x=Note { mark:Some(v), reply:Ok(w) };
                let fresh=s.get::<_,Note>(&7u32).unwrap_or(x);
                selected.mark.is_none() && selected.reply.is_err()
                    && fresh.mark.is_some() && fresh.reply.is_ok()
            }
        }"#,
        "selected.mark.is_none()",
        "selected.mark.is_some()",
    );
}

#[test]
fn nested_records_and_typed_lookups_only_erase_tags_on_the_wire() {
    checked_record(
        r#"
        #[contracttype] pub struct Envelope { pub note:Note }
        fn enclose(note:Note)->Envelope { Envelope { note } }
        #[contractimpl] impl Test {
            pub fn stored(e:Env, v:Val, w:Val)->bool
                reads { instance[7u32] }
                modifies { instance[7u32] }
                ensures { result == v.is_void() }
            {
                let s=e.storage().instance();
                let local=enclose(Note { mark:Some(v), reply:Ok(w) });
                s.set(&7u32,&local);
                let loaded:Option<Envelope>=s.get(&7u32);
                local.note.mark.is_some() && local.note.reply.is_ok()
                    && loaded.unwrap().note.mark.is_none()
            }
        }"#,
        "loaded.unwrap().note.mark.is_none()",
        "loaded.unwrap().note.mark.is_some()",
    );
}

#[test]
fn record_update_returns_the_callback_value_and_stores_its_wire_value() {
    checked_record(
        r#"
        fn new_note(_prior:Option<Note>)->Note {
            Note {
                mark:Some(Val::from_void().to_val()),
                reply:Ok(Error::from_contract_error(7).to_val()),
            }
        }
        #[contractimpl] impl Test {
            pub fn refresh(e:Env)->(bool,bool,bool,bool)
                reads { instance[7u32] }
                modifies { instance[7u32] }
                ensures { result.0 && result.1 && result.2 && result.3 }
            {
                let s=e.storage().instance();
                let fresh=s.update(&7u32,new_note);
                let saved:Note=s.get(&7u32).unwrap();
                (fresh.mark.is_some(), fresh.reply.is_ok(),
                 saved.mark.is_none(), saved.reply.is_err())
            }
        }"#,
        "saved.reply.is_err()",
        "saved.reply.is_ok()",
    );
}

#[test]
fn record_try_update_converts_only_on_success() {
    checked_record(
        r#"
        fn refresh(old:Option<Note>)->Result<Note,Error> {
            if old.is_some() { return Err(Error::from_contract_error(9)); }
            Ok(Note {
                mark:Some(Val::from_void().to_val()),
                reply:Ok(Error::from_contract_error(8).to_val()),
            })
        }
        #[contractimpl] impl Test {
            pub fn run(e:Env)->bool
                reads { instance[7u32] }
                modifies { instance[7u32] }
                ensures { result }
            {
                let s=e.storage().instance();
                s.remove(&7u32);
                let first:Result<Note,Error>=s.try_update(&7u32,refresh);
                let second:Result<Note,Error>=s.try_update(&7u32,refresh);
                let stored:Note=s.get(&7u32).unwrap();
                first.unwrap().mark.is_some() && second.is_err()
                    && stored.mark.is_none() && stored.reply.is_err()
            }
        }"#,
        "second.is_err()",
        "second.is_ok()",
    );
}

#[test]
fn record_conditionals_and_receivers_keep_the_same_rust_layout() {
    checked_record(
        r#"
        impl Note {
            fn write(&mut self, v:Val, w:Val) {
                self.mark=Some(v);
                self.reply=Ok(w);
            }
            fn ready(&self)->bool { self.mark.is_some() && self.reply.is_ok() }
        }
        #[contractimpl] impl Test {
            pub fn run(mut old:Note, v:Val, w:Val, keep:bool)->bool
                reads {}
                ensures { result }
            {
                old.write(v,w);
                let choice = if keep { old } else { Note{mark:Some(v),reply:Ok(w)} };
                choice.ready()
            }
        }"#,
        "self.reply.is_ok()",
        "self.reply.is_err()",
    );
}

#[test]
fn generic_helper_signatures_use_the_named_record_without_encoding_it() {
    checked_record(
        r#"
        fn identity<T>(item:T)->T { item }
        fn replace<T>(slot:&mut T, item:T) { *slot=item; }
        #[contractimpl] impl Test {
            pub fn run(v:Val, w:Val)->bool ensures { result } {
                let item=Note{mark:Some(v),reply:Ok(w)};
                let mut next:Note=identity::<Note>(item);
                let a=next.mark.is_some() && next.reply.is_ok();
                replace(&mut next, identity(Note{mark:Some(v),reply:Ok(w)}));
                a && next.mark.is_some() && next.reply.is_ok()
            }
        }"#,
        "next.reply.is_ok()",
        "next.reply.is_err()",
    );
}

#[test]
fn a_record_inside_a_result_keeps_its_error_variant_across_the_boundary() {
    checked_record(
        r#"
        #[contractimpl] impl Test {
            pub fn wrap(n:Note, reject:bool)->Result<Note,Error>
                reads {} ensures { result.is_err() == reject }
            {
                let x:Result<Note,Error>=if reject {
                    Err(Error::from_contract_error(5))
                } else { Ok(n) };
                x
            }
        }"#,
        "result.is_err()",
        "result.is_ok()",
    );
}

#[test]
fn a_recursive_wire_record_is_not_expanded_without_limit() {
    let failure = crate::diagnostic(
        r#"
        #[contracttype] pub struct Invalid { pub mark:Option<Val>, pub next:Invalid }
        #[contract] struct Test;
        #[contractimpl] impl Test {
            pub fn observe(n:Invalid)->bool { n.mark.is_some() }
        }"#,
    );
    assert!(
        failure.contains("recursive or excessively large SDK record"),
        "{failure}"
    );
}

#[test]
fn checked_lookups_keep_both_record_presence_and_the_outer_status() {
    checked_record(
        r#"
        #[contractimpl] impl Test {
            pub fn values(e:Env, v:Val)->bool
                reads { instance[7u32] }
                modifies { instance[7u32] }
                ensures { result == v.is_void() }
            {
                let s=e.storage().instance();
                let n=Note { mark:Some(v), reply:Ok(v) };
                s.set(&7u32, &Some(n));
                let outer:Option<Option<Note>>=s.get(&7u32);
                outer.is_some() && outer.unwrap().unwrap().mark.is_none()
            }
            pub fn amend(entries:Vec<Note>, v:Val)->bool
                reads {} ensures { result }
            {
                let found:Result<Option<Note>,ConversionError>=entries.try_get(0);
                match found {
                    Ok(Some(n)) => {
                        let mut draft=n;
                        draft.mark=Some(v);
                        draft.mark.is_some()
                    }
                    Ok(None) => true,
                    Err(_) => true,
                }
            }
        }"#,
        "outer.unwrap().unwrap().mark.is_none()",
        "outer.unwrap().unwrap().mark.is_some()",
    );
}

#[test]
fn an_sdk_return_encodes_some_void_as_none_for_every_valid_input() {
    let src = r#"
    #[contract] struct Test;
    #[contractimpl] impl Test {
        pub fn echo(v:Val)->Option<Val>
            reads {}
            ensures { result.is_none() == v.is_void() }
        { Some(v) }
    }"#;
    model(src);
    let err = proof_error(&src.replace("== v.is_void()", "!= v.is_void()"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn a_returned_error_keeps_its_code_and_rejects_the_call() {
    let src = r#"
    #[contract] struct Test;
    #[contractimpl] impl Test {
        pub fn echo(n:u32, fail:bool)->Result<Val,Error>
            traps_if { fail }
            ensures { result.is_ok() }
        {
            let v=if fail { Error::from_contract_error(n).to_val() } else { n.to_val() };
            Ok(v)
        }
    }"#;
    model(src);
    let err = proof_error(&src.replace("traps_if { fail }", "traps_if { !fail }"));
    assert!(err.contains("traps_if"), "{err}");
}

#[test]
fn private_functions_keep_both_variants_even_with_a_reserved_word() {
    model(
        r#"
    fn lift(v:Val)->Option<Val>{ Some(v) }
    fn wrap(v:Val)->Result<Val,Error>{ Ok(v) }
    fn some(v:&Option<Val>)->bool{ v.is_some() }
    fn good(v:&Result<Val,Error>)->bool{ v.is_ok() }
    #[contract] struct Test;
    #[contractimpl] impl Test {
        pub fn flags(v:Val)->bool
            ensures { result }
        {
            let a:Option<Val> = lift(v);
            let b:Result<Val,Error> = wrap(Error::from_contract_error(5).to_val());
            some(&a) && good(&b)
        }
    }"#,
    );
}

#[test]
fn an_error_as_a_payload_remains_ok_until_an_sdk_conversion() {
    model(
        r#"
    #[contract] struct Test;
    #[contractimpl] impl Test {
        pub fn pass(v:Result<Val,Error>)->Result<Val,Error>
            reads {}
            ensures { result.is_ok() }
        {
            let copy:Result<Val,Error> = v;
            copy
        }
        pub fn choose(v:Val, ok:bool)->bool
            ensures { result == ok }
        {
            let value:Result<Val,Error> = if ok {Ok(v)} else { Err(Error::from_contract_error(9)) };
            value.is_ok()
        }
    }"#,
    );
}

#[test]
fn serializing_a_rust_option_preserves_value_not_local_presence() {
    model(
        r#"
    #[contract] struct Test;
    #[contractimpl] impl Test {
        pub fn observe(e:Env, v:Val)->bool
            ensures { result }
        {
            let held = Some(v);
            let raw: Val = held.into_val(&e);
            held.is_some() && raw.is_void() == v.is_void()
        }
    }"#,
    );
}

#[test]
fn stored_option_is_decoded_from_the_word_when_the_key_exists() {
    model(
        r#"
    #[contract] struct Test;
    #[contractimpl] impl Test {
        pub fn observe(e:Env, v:Val)->bool
            reads { instance[7u32] }
            modifies { instance[7u32] }
            ensures { result == v.is_void() }
        {
            let s=e.storage().instance();
            s.set(&7u32,&Some(v));
            let item:Option<Val> = s.get(&7u32).unwrap();
            item.is_none()
        }
    }"#,
    );
}

#[test]
fn a_record_field_keeps_local_presence_until_storage_serialization() {
    model(
        r#"
    #[contracttype] pub struct Cell { pub item:Option<Val> }
    #[contract] struct Test;
    #[contractimpl] impl Test {
        pub fn observe(e:Env, v:Val)->(bool,bool)
            reads { instance[7u32] }
            modifies { instance[7u32] }
            ensures { result.0 && result.1 == v.is_void() }
        {
            let s=e.storage().instance();
            let x=Cell{item:Some(v)};
            let had=x.item.is_some();
            s.set(&7u32,&x);
            let y:Cell=s.get(&7u32).unwrap();
            (had,y.item.is_none())
        }
    }"#,
    );
}
