use crate::{contract, error, model, rejected};
use rattle_soroban::compile_unverified;

fn body(output: &str, source: &str) -> String {
    format!(
        r#"
        use soroban_sdk::xdr::{{ToXdr,FromXdr}};
        type Row = Vec<u32>;
        type List<T> = Vec<T>;
        type Table = Map<u32,u32>;
        type Buffer = Bytes;
        type Word = BytesN<2>;
        type Amount = u32;
        const N:usize = 2;
        #[contracttype] pub struct Mark {{ pub value:u32 }}
        fn pair(n:u32) -> [u32;2] {{ [n,7u32] }}
        #[contractimpl] impl Test {{
            pub fn f(e:Env,n:u32,x:Word,u:Row,m:Table,raw:Val) -> {output} {{
                {source}
            }}
        }}"#
    )
}

fn same(output: &str, ordinary: &str, qualified: &str) {
    let emit = |source| {
        compile_unverified(&contract(&body(output, source)))
            .unwrap_or_else(|why| panic!("{source}: {why}"))
            .wasm
    };
    assert_eq!(emit(ordinary), emit(qualified), "{qualified}");
}

fn invalid(source: &str, expected: &str) {
    let why = error(&body("()", &format!("let _ = {source};")));
    assert!(why.contains(expected), "{source}: {why}");
}

#[test]
fn qualified_constructors_keep_owner_and_method_arguments_separate() {
    for (output, ordinary, qualified) in [
        ("Row", "Vec::new(&e)", "<Vec<u32>>::new(&e)"),
        ("Row", "Vec::new(&e)", "<List<u32>>::new(&e)"),
        ("Table", "Map::new(&e)", "<Table>::new(&e)"),
        ("Bytes", "Bytes::new(&e)", "Buffer::new(&e)"),
        (
            "Row",
            "Vec::from_array(&e,[n,7])",
            "Vec::<u32>::from_array::<2>(&e,[n,7])",
        ),
        (
            "Row",
            "Vec::from_array(&e,[n,7])",
            "Row::from_array::<N>(&e,[n,7])",
        ),
        (
            "Row",
            "Vec::from_array(&e,[n;2])",
            "<Row>::from_array::<{2}>(&e,[n;2])",
        ),
        (
            "Row",
            "Vec::from_array(&e,pair(n))",
            "List::<u32>::from_array::<2>(&e,pair(n))",
        ),
        (
            "Row",
            "Vec::from_slice(&e,&[n,n])",
            "<Row>::from_slice(&e,&[n,n])",
        ),
        (
            "Table",
            "Map::from_array(&e,[(n,7)])",
            "Map::from_array::<1>(&e,[(n,7)])",
        ),
        (
            "Table",
            "Map::from_array(&e,[])",
            "<Map<u32,u32>>::from_array::<0>(&e,[])",
        ),
        (
            "Bytes",
            "Bytes::from_array(&e,&[2u8;4])",
            "Bytes::from_array::<4>(&e,&[2u8;4])",
        ),
        (
            "Bytes",
            r#"Bytes::from_array(&e,b"abc")"#,
            r#"Buffer::from_array::<3>(&e,b"abc")"#,
        ),
        (
            "Bytes",
            "Bytes::from_array(&e,&[1,2])",
            "<Bytes>::from_array::<_>(&e,&[1,2])",
        ),
        (
            "Word",
            "BytesN::from_array(&e,&[1,2])",
            "<Word>::from_array(&e,&[1,2])",
        ),
    ] {
        same(output, ordinary, qualified);
    }
}

#[test]
fn explicit_iterator_types_preserve_collection_and_iteration_bounds() {
    for (ordinary, qualified) in [
        (
            "Vec::from_iter(&e,[n,7])",
            "<Vec<u32>>::from_iter(&e,[n,7])",
        ),
        ("Vec::from_iter(&e,[n,n])", "Row::from_iter::<_>(&e,[n,n])"),
        (
            "let a=[n,n]; Vec::from_iter(&e,a)",
            "let a=[n,n]; Vec::from_iter::<[u32;2]>(&e,a)",
        ),
        (
            "Vec::from_iter(&e,[n,n])",
            "Vec::from_iter::<[u32;2]>(&e,[n,n])",
        ),
        (
            "Vec::from_iter(&e,[n,7])",
            "Vec::<u32>::from_iter::<[u32;2]>(&e,[n,7])",
        ),
        (
            "#[bounded(2)] Vec::from_iter(&e,u)",
            "#[bounded(2)] <Row>::from_iter::<Vec<u32>>(&e,u)",
        ),
    ] {
        same("Row", ordinary, qualified);
    }
}

#[test]
fn constructor_parameters_cannot_erase_reference_width_or_element_type() {
    for (source, expected) in [
        (
            "Vec::<u32>::from_array::<3>(&e,[n,n])",
            "matching array length",
        ),
        ("Map::from_array::<2>(&e,[(n,n)])", "matching array length"),
        ("Bytes::from_array::<1>(&e,&[1,2])", "matching array length"),
        ("Bytes::from_array::<2>(&e,&x)", "requires a fixed array"),
        ("BytesN::<2>::from_array::<2>(&e,&[1,2])", "on BytesN"),
        ("<Word>::from_array(&e,&[1])", "expected BytesN"),
        ("Vec::from_array::<1,2>(&e,[n])", "one method parameter"),
        ("<Row>::from_array::<1,1>(&e,[n])", "one method parameter"),
        (
            "Vec::<u32>::from_iter::<[u32;1],u32>(&e,[n])",
            "one method parameter",
        ),
        ("Vec::from_array::<1>(&e,&[n])", "by value"),
        ("Bytes::from_array::<2>(&e,[1,2])", "borrow"),
        ("<Row>::from_array(&e,[true])", "expected"),
        ("<Table>::from_array(&e,[(n,true)])", "expected"),
        ("<Row>::new(e)", "borrow the Env"),
        ("<Row>::new::<2>(&e)", "takes no method parameters"),
        ("<[u8;2]>::new(&e)", "unsupported array function"),
        ("<Row>::from_slice(&e,[n,n])", "requires a shared slice"),
        ("<Row>::from_slice(&e,pair(n))", "requires a shared slice"),
        ("Amount::new(&e)", "SDK collection"),
        ("Vec::from_iter::<2>(&e,[n,n])", "iterator type"),
        ("Vec::from_iter::<[u32;2]>(&e,[n])", "matching IntoIterator"),
        (
            "Vec::from_iter::<Vec<u32>>(&e,[n,n])",
            "matching IntoIterator",
        ),
        ("Vec::from_iter::<[i32;2]>(&e,[n,n])", "expected"),
        (
            "Vec::from_iter::<[u32;2]>(&e,{let a=[true,false];a})",
            "fixed array",
        ),
    ] {
        invalid(source, expected);
    }
    let why = error(&body(
        "()",
        "let a=[true,false];let _=Vec::from_iter::<[u32;2]>(&e,a);",
    ));
    assert!(why.contains("matching IntoIterator"), "{why}");
}

#[test]
fn to_xdr_qualified_owners_encode_the_same_word_as_dot_calls() {
    for (ordinary, qualified) in [
        ("n.to_xdr(&e)", "<u32 as ToXdr>::to_xdr(n,&e)"),
        (
            "n.to_xdr(&e)",
            "<u32 as soroban_sdk::xdr::ToXdr>::to_xdr(n,&e)",
        ),
        ("n.to_xdr(&e)", "Amount::to_xdr(n,&e)"),
        ("n.to_xdr(&e)", "<_ as ToXdr>::to_xdr(n,&e)"),
        ("n.to_xdr(&e)", "<&u32 as ToXdr>::to_xdr(&n,&e)"),
        ("n.to_xdr(&e)", "ToXdr::to_xdr(n,&e)"),
        ("7u32.to_xdr(&e)", "u32::to_xdr(7,&e)"),
        ("raw.to_xdr(&e)", "<Val>::to_xdr(raw,&e)"),
        ("x.to_xdr(&e)", "BytesN::to_xdr(x,&e)"),
        ("x.to_xdr(&e)", "<Word as ToXdr>::to_xdr(x,&e)"),
        ("u.to_xdr(&e)", "Vec::to_xdr(u,&e)"),
        ("u.to_xdr(&e)", "Vec::<u32>::to_xdr(u,&e)"),
        ("m.to_xdr(&e)", "Map::to_xdr(m,&e)"),
        ("Some(n).to_xdr(&e)", "Option::to_xdr(Some(n),&e)"),
        (
            "let r:Result<u32,Error>=Ok(n);r.to_xdr(&e)",
            "let r:Result<u32,Error>=Ok(n);Result::to_xdr(r,&e)",
        ),
        (
            "let b=[1u8,2u8]; let s=&b[..]; s.to_xdr(&e)",
            "let b=[1u8,2u8]; let s=&b[..]; <&[u8] as ToXdr>::to_xdr(s,&e)",
        ),
        (
            "(n,true).to_xdr(&e)",
            "<(u32,bool) as ToXdr>::to_xdr((n,true),&e)",
        ),
        ("[1u8,2u8].to_xdr(&e)", "<[u8;2]>::to_xdr([1,2],&e)"),
        (
            r#""abc".to_xdr(&e)"#,
            r#"<&str as ToXdr>::to_xdr("abc",&e)"#,
        ),
        ("Mark{value:n}.to_xdr(&e)", "Mark::to_xdr(Mark{value:n},&e)"),
    ] {
        same("Bytes", ordinary, qualified);
    }
}

#[test]
fn qualified_xdr_rejects_conflicting_owners_borrows_and_method_arguments() {
    for (source, expected) in [
        ("u32::to_xdr(raw,&e)", "expects a borrowed"),
        ("Val::to_xdr(n,&e)", "expects a borrowed"),
        ("<u32 as ToXdr>::to_xdr(&n,&e)", "expects a borrowed"),
        ("<&u32 as ToXdr>::to_xdr(n,&e)", "expects a borrowed"),
        ("Vec::<bool>::to_xdr(u,&e)", "expects a borrowed"),
        ("BytesN::<3>::to_xdr(x,&e)", "expects a borrowed"),
        (r#"BytesN::to_xdr(b"ab",&e)"#, "matching BytesN value"),
        ("Map::to_xdr(u,&e)", "matching Map value"),
        ("Vec::to_xdr(&u,&e)", "matching Vec value"),
        ("<&[u8;2] as ToXdr>::to_xdr(&[1,2],&e)", "owned array"),
        ("u32::to_xdr(n,e)", "borrow the Env"),
        ("u32::to_xdr::<u32>(n,&e)", "takes no method"),
        ("u32::to_xdr(n)", "expects"),
        ("<u32 as FromXdr>::to_xdr(n,&e)", "ToXdr trait"),
    ] {
        invalid(source, expected);
    }
}

#[test]
fn an_inherent_to_xdr_does_not_hide_the_explicit_sdk_trait() {
    model(
        r#"
        use soroban_sdk::xdr::ToXdr;
        #[contracttype] pub struct Mark {pub value:u32}
        impl Mark {fn to_xdr(&self, delta:u32)->u32{self.value + delta}}
        #[contractimpl] impl Test {
            pub fn f(e:Env)->Bytes
                ensures {result == ToXdr::to_xdr(Mark{value:2},&e)}
            {
                let value = Mark{value:2};
                assert!(Mark::to_xdr(&value,3) == 5);
                <Mark as ToXdr>::to_xdr(value,&e)
            }
        }"#,
    );
}

#[test]
fn free_function_names_are_independent_of_fully_qualified_traits() {
    model(
        r#"
        fn new() -> u32 { 5 }
        fn to_xdr(n:u32) -> bool { n == 5 }
        #[contractimpl] impl Test {
            pub fn f()->bool
                ensures {result}
            {
                to_xdr(new())
            }
        }"#,
    );
    same("u32",
        "let b=n.to_xdr(&e); u32::from_xdr(&e,&b).unwrap()",
        "let b=<u32 as soroban_sdk::xdr::ToXdr>::to_xdr(n,&e); <u32 as soroban_sdk::xdr::FromXdr>::from_xdr(&e,&b).unwrap()");
}

#[test]
fn qualified_constructors_and_xdr_preserve_side_effects_and_proof_obligations() {
    let source = r#"
        use soroban_sdk::xdr::ToXdr;
        #[contractimpl] impl Test {
            pub fn run(e:&Env,n:u32)->Bytes
                ensures { result == n.to_xdr(e) }
            {
                let mut count = 0u32;
                let v = <Vec<u32>>::from_array::<2>(e,[{count+=1;n},count]);
                assert!(v.get(1).unwrap() == 1);
                let bytes = <u32 as ToXdr>::to_xdr({ count+=1; v.get(0).unwrap() }, e);
                assert!(count == 2);
                bytes
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("result ==", "result !=")).contains("ensures"));
}

#[test]
fn encoded_array_inputs_infer_nested_variants_and_repeat_each_initializer_once() {
    for (ty, item) in [
        ("Option<Result<Val, Error>>", "Some(Ok(raw))"),
        ("Result<Option<Val>, Error>", "Ok(Some(raw))"),
    ] {
        let body = r#"
            type Entry=TYPE;
            #[contractimpl] impl Test {
                pub fn read(e: Env,raw:Val)->(u32,bool,bool,bool,u32)
                    reads {}
                    ensures { result.0==1111u32 }
                    ensures { result.1==raw.is_void() }
                    ensures { result.2==raw.is_void() }
                    ensures { result.3==raw.is_void() }
                    ensures { result.4==1u32 }
                {
                    let mut calls=0u32;
                    let a=Vec::<Entry>::from_array(&e,[{calls+=1;ITEM};2]);
                    let b=Vec::<Entry>::from_slice(&e,&[{calls+=10;ITEM};2]);
                    let row:[Entry;2]=[{calls+=100;ITEM};2];
                    let c=Vec::<Entry>::from_iter::<[Entry;2]>(&e,row);
                    let m=Map::<u32,Entry>::from_array(&e,[(7,{calls+=1000;ITEM});2]);
                    (
                        calls,
                        a.to_vals().get_unchecked(1).is_void(),
                        b.to_vals().get_unchecked(0).is_void(),
                        c.to_vals().get_unchecked(1).is_void(),
                        m.len()
                    )
                }
            }"#
        .replace("TYPE", ty)
        .replace("ITEM", item);
        model(&body);
        for bad in [
            body.replace("1111u32", "2222u32"),
            body.replace("result.2==", "result.2!="),
        ] {
            let why = rejected(&bad);
            assert!(why.contains("ensures"), "{why}");
        }
        for bad in [
            body.replace("from_iter::<[Entry;2]>", "from_iter::<[Entry;3]>"),
            body.replace("from_iter::<[Entry;2]>", "from_iter::<[u32;2]>"),
            body.replace("(&e,row)", "(&e,&row)"),
        ] {
            let why = error(&bad);
            assert!(why.contains("matching IntoIterator"), "{why}");
        }
    }
}

#[test]
fn a_borrowed_slice_serializes_only_the_live_prefix() {
    let body = r#"
        type Entry=Option<Result<Val, Error>>;
        #[contractimpl] impl Test {
            pub fn read(e:Env,raw:Val,n:u32)->(u32,bool)
                reads {}
                traps_if { n>2 }
                ensures { result.0==n }
                ensures { result.1==(n==0 || raw.is_void()) }
            {
                let row:[Entry;2]=[Some(Ok(raw)),None];
                let view:&[Entry]=&row[..n as usize];
                let items=Vec::<Entry>::from_slice(&e,view);
                (items.len(), n==0 || items.to_vals().get_unchecked(0).is_void())
            }
        }
    "#;
    model(body);
    for wrong in [
        body.replace("result.0==n", "result.0==2"),
        body.replace("n>2", "n>=2"),
        body.replace("raw.is_void()", "!raw.is_void()"),
    ] {
        let why = rejected(&wrong);
        assert!(why.contains("ensures") || why.contains("traps_if"), "{why}");
    }
}
