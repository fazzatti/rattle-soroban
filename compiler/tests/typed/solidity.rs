use crate::{diagnostic, model, proof_error};

#[test]
fn static_words_decode_only_the_declared_prefix_and_preserve_field_order() {
    let source = r#"
        use alloy_sol_types::{sol as schema, SolValue};
        schema! {
            struct Transfer { bytes32 recipient; uint amount; }
            struct Receipt { uint256 total; bytes32 destination; }
        }
        #[contract]pub fn rearrange()->bool ensures{result}{
            let mut input = [0u8; 67];
            input[0]=7; input[31]=9; input[63]=42; input[64]=255;
            let item: Transfer=Transfer::abi_decode(&input).unwrap();
            let mut order=0u32;
            let receipt=Receipt{
                destination: { order+=1; item.recipient },
                total: { order*=3; item.amount },
            };
            let encoded=receipt.abi_encode();
            let back=Receipt::abi_decode(&encoded).unwrap().abi_encode();
            order==3 && encoded.len()==64 && encoded[0]==0 && encoded[31]==42 &&
              back[32]==7 && back[63]==9 && Transfer::abi_decode(&input[..63]).is_err()
        }"#;
    model(source);
    assert!(proof_error(&source.replace("back[32]==7", "back[32]==42")).contains("rearrange"));
}

#[test]
fn unsigned_words_wrap_in_both_directions_without_host_overflow() {
    let source = r#"
        alloy_sol_types::sol! { struct Balance { uint256 high; uint256 low; } }
        #[contract]pub fn fold()->bool ensures{result}{
            let mut words = [255u8; 64];
            let zero=Balance::abi_decode(&[0u8;64]).unwrap();
            let mut max=Balance::abi_decode(&words).unwrap();
            let mut data=[0u8;64]; data[63]=1;
            let one=Balance::abi_decode(&data).unwrap();
            let diff=Balance{high:zero.high-one.low,..one};
            max.low += one.low;
            max.high -= one.low;
            let next=Balance{low:max.low+one.low,..max};
            let bytes=next.abi_encode();
            bytes[0]==255 && bytes[31]==254 && bytes[32]==0 && bytes[63]==1 &&
              diff.abi_encode()[31]==255 && diff.high>diff.low && max.low==zero.low
        }"#;
    model(source);
    assert!(proof_error(&source.replace("bytes[63]==1", "bytes[63]==0")).contains("fold"));
}

#[test]
fn mutable_copy_checks_length_and_keeps_the_neighbors_and_alias() {
    model(
        r#"
        #[contract]pub fn copy(data:Bytes, start:u32)->bool
            requires{data.len()==2 && start==1}ensures{result}{
            let mut row=[9u8,8,7,6];
            let part=&mut row[start as usize..3];
            data.copy_into_slice(part);
            let same=part[1] as u32==data.get(1).unwrap();
            same && row[0]==9 && row[3]==6 && row[1] as u32==data.get(0).unwrap()
        }"#,
    );
    model(
        r#"
        #[contract]pub fn copy(data:Bytes) traps_if{data.len()!=2}{
            let mut row=[9u8;4]; data.copy_into_slice(&mut row[1..3]);
        }"#,
    );
    model(
        r#"
        #[contract]pub fn copy(s:String)->bool requires{s.len()<=4}ensures{result}{
            let mut row=[0u8;5]; let mut part=&mut row[1..1+s.len() as usize];
            s.copy_into_slice(&mut part);
            let n=part.len();n as u32==s.len() && row[0]==0
        }"#,
    );
}

#[test]
fn bounded_copy_and_fallible_decode_distinguish_short_inputs_and_capacity() {
    model(
        r#"
        use alloy_sol_types::{sol,SolValue};
        sol! { struct Pair { uint256 lhs; uint256 rhs; } }
        #[contracterror]#[repr(u32)]pub enum Failure { Short=1 }
        #[contract]pub struct Counter;
        #[contractimpl]impl Counter {
            pub fn sum(e:&Env, data:Bytes)->Result<Bytes,Failure>
                traps_if{data.len()<64 || data.len()>72}ensures{result.is_ok()}{
                let mut storage=[0u8;72];
                let mut window=&mut storage[..data.len() as usize];
                data.copy_into_slice(&mut window);
                let mut pair=Pair::abi_decode(&window).map_err(|_|Failure::Short)?;
                pair.lhs=pair.lhs+pair.rhs;
                Ok(Bytes::from_slice(e,&pair.abi_encode()))
            }
        }"#,
    );
    model(
        r#"
        #[contract]pub fn capped(data:Bytes)traps_if{data.len()>72}{
            let mut storage=[0u8;72];
            let mut window=&mut storage[..data.len() as usize];
            data.copy_into_slice(&mut window);
        }"#,
    );
}

#[test]
fn word_conversions_model_length_and_big_endian_twos_complement() {
    model(
        r#"
        #[contract]pub fn roundtrip(x:U256,y:I256)->bool ensures{result}{
            U256::from_be_bytes(x.to_be_bytes())==x && I256::from_be_bytes(y.to_be_bytes())==y
        }"#,
    );
    model(
        r#"
        #[contract]pub fn loads(bytes:Bytes)->U256 traps_if{bytes.len()!=32}{
            U256::from_be_bytes(bytes)
        }"#,
    );
    model(
        r#"
        #[contract]pub fn signs()->bool ensures{result}{
            let mut input=[255u8;32]; input[31]=254;
            let signed=I256::from_be_bytes(input);
            let bytes=signed.to_be_bytes();
            signed<0 && bytes.get(0).unwrap()==255 && bytes.get(31).unwrap()==254
        }"#,
    );
    model(
        r#"
        #[contract]pub fn indexed(x:U256,i:u32)->u32
            requires{i==31 && x==258}ensures{result==2}{
            x.to_be_bytes().get(i).unwrap()
        }"#,
    );
    assert!(proof_error(
        r#"#[contract]pub fn load(bytes:Bytes)->U256
        requires{true}{U256::from_be_bytes(bytes)}"#
    )
    .contains("load"));
}

#[test]
fn invalid_schema_and_unsupported_imports_are_rejected() {
    for (schema, why) in [
        ("sol!{}", "expected a struct declaration"),
        ("sol! malformed;", "expected"),
        ("sol!{struct A{}}", "1 to 60"),
        ("sol!{struct A{bytes x;}}", "static bytes32 and uint256"),
        ("sol!{struct A{uint x;uint x;}}", "duplicate sol! field"),
        (
            "sol!{struct A{uint x;}struct A{uint y;}}",
            "duplicate or reserved",
        ),
        ("use alloy_sol_types::Unknown;", "Unknown"),
    ] {
        let err = diagnostic(&format!("{schema} #[contract]pub fn test(){{}}"));
        assert!(err.contains(why), "{schema} => {err}");
    }
}

#[test]
fn invalid_word_operations_and_accidental_public_encoding_fail_closed() {
    for (body, why) in [
        ("Row::abi_decode(3u32)", "expects a byte slice"),
        (
            "Row::decode_unchecked(&[0u8;64])",
            "unknown function Row::decode_unchecked",
        ),
        ("Row{0:row.a}", "named sol! fields"),
        ("Row{c:row.a}", "unknown field c"),
        ("Row{a:row.a,a:row.a}", "duplicate field a"),
        ("Row{a:row.a}", "Row"),
        ("Row{a:row.b,b:row.a}", "SolBytes32"),
        ("row.c", "unknown field c"),
        ("row.b*row.b", "modular uint256"),
        ("row.into_val()", "encode a sol! value"),
        ("row.a.into_val()", "encode a sol! value"),
        ("row.b.into_val()", "encode a sol! value"),
    ] {
        let err = diagnostic(&format!(
            r#"
            sol!{{struct Row{{bytes32 a;uint256 b;}}}}
            #[contract]pub fn test(){{
                let row=Row::abi_decode(&[0u8;64]).unwrap();
                let _={body};
            }}"#
        ));
        assert!(err.contains(why), "{body} => {err}");
    }
    let err = diagnostic(
        "#[contract]pub fn copy(data:Bytes) requires{data.copy_into_slice(&mut data)==()}{}",
    );
    assert!(err.contains("belongs in the function body"), "{err}");
}

#[test]
fn local_payload_names_take_precedence_over_sdk_conversions() {
    model(
        r#"
        sol!{struct Word{uint256 value;}}
        #[contracttype] pub enum AddressPayload { ContractIdHash(u32) }
        #[contract] pub fn decode()->u32 ensures{result==7}{
            let word=Word::abi_decode(&[7u8;32]).unwrap();
            let payload=AddressPayload::ContractIdHash(word.abi_encode()[0] as u32);
            match payload { AddressPayload::ContractIdHash(n)=>n }
        }"#,
    );
}

#[test]
fn every_pair_of_words_is_total_and_congruent_modulo_two_to_256() {
    // The specification uses mathematical integers. The generated program
    // uses guarded host operations on individual fixed-width words.
    let guest = include_str!("../parity/wallet/contract.rt");
    let (_, source) = guest.split_once("#![soroban]").unwrap();
    model(source);
    let incorrect = source.replace("first.n + second.n", "first.n - second.n");
    let err = proof_error(&incorrect);
    assert!(
        err.contains("arithmetic") && err.contains("Verification failed"),
        "{err}"
    );
}

#[test]
fn alloy_records_can_pass_through_private_helpers_in_either_declaration_order() {
    model(
        r#"
        fn change(mut v:Entry)->Entry{ v.debit+=v.credit; v }
        type Entry=Book;
        sol!{struct Book {uint256 debit;uint256 credit;}}
        #[contract]pub fn run()->bool ensures{result}{
            let mut data=[0u8;64];
            data[31]=124;data[63]=132;
            let start=Book::abi_decode(&data).unwrap();
            let updated=change(start).abi_encode();
            updated[30]==1 && updated[31]==0 && updated[63]==132
        }"#,
    );
    for boundary in [
        "#[contract]pub fn invalid(v:Book)->Book{v}",
        "#[contract]pub fn invalid(v:Option<Book>){}",
        "#[contracttype]struct Response{v:Book}#[contract]pub fn invalid(){}",
    ] {
        let err = diagnostic(&format!("sol!{{struct Book{{uint256 x;}}}} {boundary}"));
        assert!(err.contains("encode a sol! value"), "{boundary} => {err}");
    }
}

#[test]
fn module_paths_and_aliases_share_the_same_static_layout() {
    model(
        r#"
        use wire::Payload as Body;
        #[contract]pub fn read()->bool ensures{result}{
            let p=Body::abi_decode(&[17u8;64]).unwrap();
            let q=wire::Pair{value:p.total,tag:p.tag};
            q.abi_encode()[31]==17
        }
        mod wire{
            schema!{
                struct Pair{uint256 value;bytes32 tag;}
                struct Payload{bytes32 tag;uint256 total;}
            }
            use alloy_sol_types::sol as schema;
        }"#,
    );
}

#[test]
fn copy_evaluates_the_source_then_the_window_once_and_supports_exclusive_views() {
    model(
        r#"
        #[contract]pub fn copy(data:Bytes)->bool requires{data.len()==2}ensures{result}{
            let mut calls=0u32;
            let mut row=[0u8;4];
            ({calls+=1; data.clone()}).copy_into_slice(
                &mut row[{calls*=2;1}..{calls+=3;3}]
            );
            let mut full=[0u8;2];
            data.copy_into_slice(full.as_mut_slice());
            let mut heap=alloc::vec![0u8;2];
            data.copy_into_slice(&mut heap);
            calls==5 && row[1]==full[0] && row[2]==heap[1]
        }"#,
    );
    model(
        r#"
        #[contract]pub fn copy(data:Bytes)->bool requires{data.len()==2}ensures{result}{
            let mut row=[4u8;4];
            data.copy_into_slice(row.get_mut(1..3).unwrap());
            row[0]==4 && row[1] as u32==data.get(0).unwrap() &&
                row[2] as u32==data.get(1).unwrap() && row[3]==4
        }"#,
    );
    for (dest, why) in [
        ("&mut row[1..]", "mutable local"),
        ("&row[..]", "&mut array"),
        ("row", "&mut array"),
        ("row.as_mut_slice()", "mutable local"),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn copy(d:Bytes){{let row=[0u8;4];d.copy_into_slice({dest});}}"
        ));
        assert!(err.contains(why), "{dest}: {err}");
    }
}

#[test]
fn fixed_slices_and_signed_extremes_use_big_endian_positions() {
    model(
        r#"
        sol!{struct Single{bytes32 id;}}
        #[contract]pub fn load(x:BytesN<32>)->bool ensures{result}{
            let v=Single::abi_decode(&x).unwrap();
            let b=v.abi_encode();
            b.len()==32 && b[0] as u32==x.get(0).unwrap() && b[31] as u32==x.get(31).unwrap()
        }"#,
    );
    model(
        r#"
        #[contract]pub fn extremes()->bool ensures{result}{
            let mut negative=[0u8;32];negative[0]=128;
            let mut positive=[255u8;32];positive[0]=127;
            let min=I256::from_be_bytes(negative);
            let max=I256::from_be_bytes(positive);
            let all=U256::from_be_bytes(&[255u8;32]);
            let minus=I256::from_be_bytes(all.to_be_bytes());
            minus== -1 && U256::from_be_bytes(minus.to_be_bytes())==all &&
                min==I256::min_value() && max==I256::max_value() &&
                all==U256::max_value() && min.to_be_bytes().get(0).unwrap()==128 &&
                min.to_be_bytes().get(31).unwrap()==0 && max.to_be_bytes().get(0).unwrap()==127
        }"#,
    );
    let err = proof_error(
        r#"
        #[contract]pub fn reversed()->u32 ensures{result==1}{
            let mut input=[0u8;32]; input[31]=1;
            let value=U256::from_be_bytes(input);
            value.to_be_bytes().get(0).unwrap()
        }"#,
    );
    assert!(err.contains("reversed"), "{err}");
}

#[test]
fn schema_limit_matches_the_pinned_alloy_tuple_implementations() {
    let fields = (0..60)
        .map(|i| format!("uint256 n{i};"))
        .collect::<String>();
    let source = format!(
        r#"
        sol!{{struct Row{{{fields}}}}}
        #[contract]pub fn final_word(data:BytesN<1920>)->bool ensures{{result}}{{
            let row=Row::abi_decode(&data).unwrap();
            let short=Row::abi_decode(&[0u8;32]);
            row.abi_encode().len()==1920 && short.is_err()
        }}"#
    );
    model(&source);
    let extra = source.replace("uint256 n59;", "uint256 n59; uint256 n60;");
    assert!(diagnostic(&extra).contains("1 to 60"));
}

#[test]
fn fixed_and_empty_copy_windows_have_exact_length_guards() {
    model(
        r#"
        #[contract]pub fn copy(data:Bytes,out:BytesN<2>)->BytesN<2>
            traps_if{data.len()!=2}
            ensures{result.get(1).unwrap()==data.get(1).unwrap()}{
            let mut target=out;
            data.copy_into_slice(&mut target);
            target
        }"#,
    );
    model(
        r#"
        #[contract]pub fn empty(data:Bytes)->bool
            requires{data.is_empty()}traps_if{!data.is_empty()}ensures{result}{
            let mut row=[1u8,2];
            data.copy_into_slice(&mut row[1..1]);
            row[0]==1 && row[1]==2
        }"#,
    );
    let err = proof_error(
        r#"
        #[contract]pub fn modified(data:Bytes)->bool requires{data.len()==2}ensures{result}{
            let mut row=[0u8;2]; data.copy_into_slice(&mut row); row[0]==0
        }"#,
    );
    assert!(err.contains("Verification failed"), "{err}");
}
