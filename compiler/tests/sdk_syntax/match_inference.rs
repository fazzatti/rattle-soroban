//! A type learned from a sibling should emit exactly the same Wasm
//! as an explicit annotation, including destructive SDK reads.
use crate::{contract, error, model, rejected};
use rattle_soroban::compile_unverified;

fn inferred(body: &str, ty: &str) {
    let annotated = body.replacen("let status =", &format!("let status: {ty} ="), 1);
    assert_ne!(body, annotated);
    let wasm = |code: &str| compile_unverified(&contract(code)).unwrap().wasm;
    assert_eq!(wasm(body), wasm(&annotated), "{body}");
}

#[test]
fn a_nested_pop_infers_the_first_two_arms_without_retyping_the_error() {
    inferred(
        r#"type Word = [u8; 4];
        #[contractimpl] impl Test {
            pub fn nested(e: Env, raw: Val) -> (u32, u32) {
                let mut items = Vec::<Option<Word>>::from_val(&e, &raw);
                let status = match items.try_pop_front() {
                    Ok(None) => 0,
                    Ok(Some(None)) => 1,
                    Ok(Some(Some(word))) => u32::from_be_bytes(word),
                    Err(err) => err.get_code(),
                };
                (status, items.len())
            }
        }"#,
        "u32",
    );
}

#[test]
fn the_call_result_or_suffix_sets_the_width_before_range_checking() {
    for (ty, body) in [
        ("u32", "fn read(v:Option<Error>)->u32 {
            let status = match v {None=>0,Some(err)=>err.get_code()}; status
        }"),
        ("u32", "fn read(b:bool,v:BytesN<4>)->u32 {
            let status = match b {true=>{(4294967295)},_=>u32::from_be_bytes(v.to_array())}; status
        }"),
        ("i64", "fn read(b:bool,v:BytesN<8>)->i64 {
            let status = match b {true=>-9223372036854775808,false=>i64::from_be_bytes(v.to_array())}; status
        }"),
        ("i8", "fn read(b:bool)->i32 {
            let status = match b {true=>-128,_=>127i8}; status as i32
        }"),
        ("u16", "fn read(b:bool)->u32 {
            let status = match b {true=>65535,false=>0u16}; status as u32
        }"),
        ("u32", "fn read(v:i64,row:Option<u32>)->(u32,i64) {
            let status = match row {None=>0,Some(v)=>v}; (status,v)
        }"),
        ("i32", "fn read(b:bool)->i32 {
            let status = match b {true=>1,false=>2}; status
        }"),
        ("i32", "fn read(b:bool)->i32 {
            let status = match b {true=>0,_=>Default::default()}; status
        }"),
        ("i32", "fn read(b:bool)->u32 {
            let status = match b {true=>-1,_=>return 8u32}; status as u32
        }"),
        ("i32", "fn read(b:bool)->u32 {
            let status = match b {true=>-1,_=>Default::default()}; status as u32
        }"),
        ("u64", "fn read(b:bool)->u32 {
            let status = match b {true=>1,_=>u64::default()}; status as u32
        }"),
    ] {
        inferred(&format!("#[contractimpl] impl Test {{ pub {body} }}"), ty);
    }
}

#[test]
fn a_leading_literal_cannot_bind_a_generic_helpers_type_parameter() {
    inferred(
        r#"fn identity<T>(value:T) -> T { value }
        #[contractimpl] impl Test {
            pub fn typed(v:Option<u64>) -> u64 {
                let status = match v { None=>0, Some(value)=>identity(value) };
                status
            }
        }"#,
        "u64",
    );
}

#[test]
fn the_scrutinee_guard_and_selected_arm_keep_their_own_effects() {
    let source = r#"#[contractimpl] impl Test {
        pub fn read(flag:bool,allow:bool)->(u32,u32)
            reads {}
            ensures { !flag || !allow || (result.0==0 && result.1==2) }
            ensures { !flag || allow || (result.0==7 && result.1==4) }
            ensures { flag || (result.0==9 && result.1==1) }
        {
            let mut visits=0u32;
            let status = match { visits+=1; flag } {
                true if { visits+=1; allow } => 0,
                true => { visits+=2; 7u32 },
                false => 9,
            };
            (status,visits)
        }
    }"#;
    inferred(source, "u32");
    model(source);
    let failure = rejected(&source.replace("visits+=2", "visits+=1"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sdk_byte_arguments_can_still_use_a_u32val_lane() {
    inferred(
        r#"#[contractimpl] impl Test {
            pub fn bytes(e:Env,n:u32)->u32 {
                let mut bytes=Bytes::new(&e);
                bytes.push_back(7u8);
                let status = match n {0=>0,1=>bytes.len(),_=>3u32};
                status
            }
        }"#,
        "u32",
    );
}

#[test]
fn invalid_literals_and_incompatible_arms_remain_errors() {
    for (arms, expected) in [
        ("0=>-1,_=>err.get_code()", "outside the range of U32"),
        (
            "0=>4294967296,_=>err.get_code()",
            "outside the range of U32",
        ),
        ("0=>256,_=>1u8", "outside the range of U8"),
        ("0=>-129,_=>0i8", "outside the range of I8"),
        ("0=>0i32,_=>err.get_code()", "expected I32, got U32"),
        ("0=>0,1=>1u64,_=>err.get_code()", "expected U64, got U32"),
        ("0=>0,1=>1u32,_=>2u8", "expected U32, got U8"),
        ("0=>0,1=>2u8,_=>1u32", "expected U8, got U32"),
        ("0=>1u32,1=>2u8,_=>3", "expected U32, got U8"),
        ("0=>2u8,1=>1u32,_=>3", "expected U8, got U32"),
        ("0=>err.get_code(),_=>{(2u8)}", "expected U32, got U8"),
        ("0=>1u32,_=>b'x'", "expected U32, got U8"),
        ("0=>0,_=>false", "expected I32, got Bool"),
        (
            "0=>0,_=>Duration::from_seconds(&e,1)",
            "expected I32, got Duration",
        ),
    ] {
        let failure = error(&format!(
            "#[contractimpl] impl Test {{ pub fn read(e:Env,n:u32,err:Error) {{
                let status = match n {{ {arms} }};
            }} }}"
        ));
        assert!(failure.contains(expected), "{arms}: {failure}");
    }
}
