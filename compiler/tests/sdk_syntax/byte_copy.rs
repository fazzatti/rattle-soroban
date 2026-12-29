//! Dynamic Bytes::copy_from_slice has overwrite semantics. Its offset
//! belongs to the destination and must not select a suffix of the source.
use crate::{contract, error, model, rejected};
use rattle_soroban::compile_unverified;
#[path = "byte_copy/transfer.rs"]
mod transfer;

#[test]
fn fixed_buffers_expose_only_the_initialized_slice() {
    let source = r#"
        use core::borrow::Borrow;
        #[contractimpl] impl Test {
            pub fn buffer(e:Env, b:Bytes)->Bytes
                traps_if { b.len() > 4 }
                ensures { result.len() == b.len() }
            {
                let temp = b.to_buffer::<4>();
                Bytes::from_slice(&e, temp.as_slice())
            }
            pub fn copied(e:Env, b:Bytes, flag:bool)->Bytes
                traps_if { flag && b.len() > 4 }
                ensures { result.len() == 1 + (if flag {b.len()} else {0u32}) }
                ensures { result.get_unchecked(0) == 0 }
                ensures { !flag || b.len()==0 || result.get_unchecked(1)==b.get_unchecked(0) }
            {
                let mut out=Bytes::new(&e);
                let source=if flag {b.to_buffer::<4>()} else {out.to_buffer::<4>()};
                let cloned=source.clone();
                let bytes:&[u8]=cloned.borrow();
                out.copy_from_slice(1,bytes);
                out
            }
        }"#;
    model(source);
    assert!(
        rejected(&source.replace("result.len() == b.len()", "result.len() == 4"))
            .contains("ensures")
    );
}

#[test]
fn fixed_buffers_do_not_implicitly_become_bytes_or_mutable_slices() {
    for (output, code, expected) in [
        ("Bytes", "buf", "BytesBuffer"),
        ("Val", "buf.into_val(&e)", "BytesBuffer"),
        ("()", "buf.reverse()", "BytesBuffer"),
        ("()", "buf.push_back(7u8)", "BytesBuffer"),
        ("()", "let _=word.to_buffer::<2>();", "requires SDK Bytes"),
        (
            "()",
            "let mut out=b;out.copy_from_slice(0,&buf);",
            "borrowed &[U8]",
        ),
    ] {
        let source = format!(
            "#[contractimpl] impl Test {{
            pub fn run(e:Env,b:Bytes,word:BytesN<2>)->{output} {{
                let mut buf=b.to_buffer::<4>();{code}
            }}
        }}"
        );
        let why = error(&source);
        assert!(why.contains(expected), "{code}: {why}");
    }
}

#[test]
fn local_arrays_preserve_both_edges_and_evaluate_index_before_source() {
    let source = r#"
    #[contractimpl] impl Test {
        pub fn patch(e:Env, word:BytesN<2>)->(Bytes,u32)
            ensures { result.0.len()==4 && result.1==2 }
            ensures { result.0.get_unchecked(0)==1 && result.0.get_unchecked(3)==4 }
            ensures { result.0.get_unchecked(1)==word.get_unchecked(0) && result.0.get_unchecked(2)==word.get_unchecked(1) }
        {
            let mut out = Bytes::from_slice(&e,&[1,2,3,4]);
            let mut calls = 0u32;
            out.copy_from_slice({calls+=1;calls},&{calls+=1;word.to_array()});
            (out,calls)
        }
    }"#;
    model(source);
    let bad = source.replace("get_unchecked(3)==4", "get_unchecked(3)==2");
    assert!(rejected(&bad).contains("ensures"));
}

#[test]
fn source_windows_preserve_gaps_and_check_their_own_end() {
    let source = r#"
    #[contractimpl] impl Test {
        pub fn patch(e:Env,word:BytesN<4>, n:u32) -> Bytes
            traps_if { n > 3 }
            ensures { result.len() == 3+n }
            ensures { result.get_unchecked(0)==7 && result.get_unchecked(1)==0 && result.get_unchecked(2)==0 }
            ensures { n==0 || result.get_unchecked(3) == word.get_unchecked(1) }
        {
            let mut out = Bytes::from_slice(&e,&[7]);
            let data = word.to_array();
            let part=&data[1..1+n as usize];
            Bytes::copy_from_slice(&mut out,3,part);
            out
        }
    }"#;
    model(source);
    let bad = source.replace("get_unchecked(1)==0", "get_unchecked(1)==7");
    assert!(rejected(&bad).contains("ensures"));
}

#[test]
fn offset_overflow_is_a_failed_copy_not_a_wrapped_write() {
    let source = r#"
    #[contractimpl] impl Test {
        pub fn overwrite(dst:Bytes,offset:u32,src:BytesN<2>)->Bytes
            traps_if { offset > 4294967293u32 }
            ensures { result.len() >= dst.len() && result.len() >= offset+2 }
            ensures { result.get_unchecked(offset) == src.get_unchecked(0) }
        {
            let mut b=dst;
            let patch=src.to_array();
            b.copy_from_slice(offset,&patch);
            b
        }
    }"#;
    model(source);
    let bad = source.replace("offset > 4294967293u32", "offset > 4294967292u32");
    assert!(rejected(&bad).contains("traps"));
}

#[test]
fn the_dynamic_source_still_has_to_be_a_borrowed_byte_slice() {
    for arg in ["&[1u32,2u32]", "&[true]", "&b", "[1u8;2]", "&raw"] {
        let why = error(&format!(
            r#"#[contractimpl]impl Test{{
            pub fn patch(mut out:Bytes,b:Bytes,raw:BytesN<2>){{out.copy_from_slice(0,{arg});}}
        }}"#
        ));
        assert!(why.contains("U8") || why.contains("byte"), "{arg}: {why}");
    }
}

#[test]
fn repeated_and_string_literals_keep_a_static_memory_range() {
    let source = r#"#[contractimpl] impl Test {
        pub fn patch(dst:Bytes)->Bytes
            ensures { result.get_unchecked(0)==97 && result.get_unchecked(1)==98 && result.get_unchecked(2)==8 }
        {
            let mut out = dst;
            out.copy_from_slice(0,b"ab");
            out.copy_from_slice(2,&[8;2]);
            out
        }
    }"#;
    model(source);
    let wasm = compile_unverified(&contract(source)).unwrap().wasm;
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &wasm[..]).unwrap();
    let imports = module
        .imports()
        .map(|i| (i.module(), i.name()))
        .collect::<Vec<_>>();
    assert_eq!(imports, [("b", "2")]);
}

#[test]
fn copying_a_window_of_a_literal_does_not_copy_the_entire_literal() {
    let s = r#"#[contractimpl] impl Test {
        pub fn patch(e:Env)->Bytes
            ensures { result.len()==2 && result.get_unchecked(0)==98 && result.get_unchecked(1)==99 }
        {
            let mut b=Bytes::new(&e);
            b.copy_from_slice(0,&b"abcd"[1..3]);
            b
        }
    }"#;
    model(s);
    assert!(rejected(&s.replace("==98", "==97")).contains("ensures"));
}
