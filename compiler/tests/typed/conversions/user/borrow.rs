use super::*;

const BASE: &str = r#"
    use core::borrow::Borrow;
    struct Key(u32);
    impl Borrow<u32> for Key{
        fn borrow(&self)->&u32{&self.0}
    }
    #[contract] struct Items;
    #[contractimpl] impl Items{
        pub fn get(n:u32)->u32 reads {} ensures {result==n}{
            let k=Key(n);
            let key:&u32=EXPR;
            *key
        }
    }"#;

#[test]
fn borrow_has_an_independent_selector_and_checked_receiver() {
    for call in [
        "k.borrow()",
        "Borrow::borrow(&k)",
        "Borrow::<u32>::borrow(&k)",
        "<Key as Borrow<u32>>::borrow(&k)",
    ] {
        model(&BASE.replace("EXPR", call));
    }
    let direct=BASE.replace("EXPR","k.borrow()").replace("#[contract] struct Items;",
        "impl TryFromVal<Env,Key> for u32{type Error=ConversionError; fn try_from_val(_:&Env,_:&Key)->Result<Self,Self::Error>{Ok(0)}} #[contract] struct Items;");
    model(&direct);
    assert!(proof_error(&direct.replace("result==n", "result!=n")).contains("ensures"));
}

#[test]
fn a_generic_borrow_does_not_change_the_item_type_or_other_vec_operations() {
    let src = r#"
        use core::borrow::Borrow;
        struct Index<T>(T);
        impl<T> Borrow<T> for Index<T>{
            fn borrow(&self)->&T {&self.0}
        }
        fn hit<K:Borrow<u32>>(items:&Vec<u32>,key:K)->bool{items.contains(key)}
        #[contract] struct C;
        #[contractimpl] impl C{
            pub fn check(items:Vec<u32>,n:u32)->bool reads {} {
                let wrapped=Index(n);
                hit(&items,wrapped)
            }
        }"#;
    model(src);
    assert!(diagnostic(&src.replace("Index(n)", "Index(true)")).contains("Borrow"));
    assert!(!diagnostic(&src.replace(
        "hit(&items,wrapped)",
        "{let mut v=items;v.push_back(wrapped);true}"
    ))
    .is_empty());
    let by_ref = src.replace("items.contains(key)", "items.contains(&key)");
    assert!(diagnostic(&by_ref).contains("by value"));
}

#[test]
fn invalid_borrow_declarations_are_rejected_without_a_use() {
    let source = BASE.replace("EXPR", "&n");
    for (valid, wrong, part) in [
        ("Borrow<u32>", "Borrow<u32,u32>", "one item"),
        ("borrow(&self)->&u32", "borrow(&self)", "fn borrow"),
        (
            "borrow(&self)",
            "borrow(&self,n:u32)",
            "only a shared receiver",
        ),
        ("->&u32", "->u32", "shared reference"),
        ("->&u32", "->&mut u32", "mutable reference"),
        ("borrow(&self)", "borrow(self)", "shared &self"),
        ("Borrow<u32>", "Borrow<Key>", "distinct item"),
    ] {
        let e = diagnostic(&source.replacen(valid, wrong, 1));
        assert!(e.contains(part), "{wrong} {e}");
    }
}

#[test]
fn qualified_lookups_reject_wrong_types_and_unborrowed_owners() {
    for call in [
        "Borrow::<u32,bool>::borrow(&k)",
        "Borrow::<u32>::borrow::<u32>(&k)",
        "Borrow::<4>::borrow(&k)",
        "Borrow::<u32>::borrow(k)",
        "Borrow::<u64>::borrow(&k)",
        "<u32 as Borrow<u32>>::borrow(&k)",
    ] {
        assert!(
            !diagnostic(&BASE.replace("EXPR", call)).is_empty(),
            "{call}"
        );
    }
}

#[test]
fn blanket_and_sdk_byte_views_have_no_custom_conversion_body() {
    let src = r#"
        use core::borrow::Borrow;
        fn same<A:Borrow<A>>(a:A)->A{a}
        #[contract] struct Items;
        #[contractimpl] impl Items{
            pub fn view(n:u32,x:BytesN<4>)->(u32,Bytes) reads {} ensures {result.0==n}{
                let word:&u32=Borrow::<u32>::borrow(&n);
                let bytes:&Bytes=Borrow::<Bytes>::borrow(&x);
                (same(*word),bytes.clone())
            }
        }"#;
    model(src);
}
