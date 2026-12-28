use crate::{diagnostic, model, proof_error};

#[test]
fn local_integer_limits_are_independent_of_the_abi() {
    model(
        r#"fn widen<T: Copy>(n:T)->T{n}
        fn small(n:i8) -> i16 { i16::from(n) }
        #[contract] pub fn limits()->bool ensures { result } {
            widen(0xffu8).wrapping_add(1) == 0 &&
            small(-128) == -128i16 &&
            (-1i16 as u8) == u8::MAX &&
            (258u32 as u8) == 2 &&
            i16::MIN.checked_div(-1).is_none() &&
            1u8.checked_shl(8).is_none() && i8::BITS == 8 &&
            i16::BITS == 16 && isize::BITS == 32 && usize::BITS == 32
        }"#,
    );
    model("#[contract] pub fn narrow(n:i32)->i32 ensures { -128 <= result && result <= 127 } { n as i8 as i32 }");
    assert!(proof_error(
        "#[contract]pub fn wrong(n:u32)->u32 ensures { result==n } { n as u8 as u32 }"
    )
    .contains("Verification failed"));
    for (ty, n) in [
        ("u8", "256"),
        ("i8", "-129"),
        ("u16", "65536"),
        ("i16", "32768"),
    ] {
        assert!(diagnostic(&format!(
            "#[contract] pub fn bad() -> u32 {{ {n}{ty} as u32 }}"
        ))
        .contains("outside the range"));
    }
}

#[test]
fn escape_sequences_preserve_the_character_and_hexadecimal_case() {
    for n in [
        0u8, 9, 10, 11, 13, 27, 32, 34, 39, 65, 90, 92, 97, 126, 127, 255,
    ] {
        let first = n.escape_ascii().next().unwrap();
        let last = n.escape_ascii().next_back().unwrap();
        model(&format!(
            r#"#[contract] pub fn escapes()->bool ensures {{ result }} {{
           let n = {n}u8;
           n.escape_ascii().next() == Some({first}u8) &&
           n.escape_ascii().last() == Some({last}u8) &&
           n.escape_ascii().next_back() == Some({last}u8) &&
           n.escape_ascii().nth(4).is_none() &&
           n.escape_ascii().len() == {len}usize
        }}"#,
            len = n.escape_ascii().len()
        ));
    }
    model(
        r#"#[contract] pub fn check()->bool ensures { result } {
        b'X'.is_ascii_uppercase() && b'q'.eq_ignore_ascii_case(&b'Q')
            && b'\xff'.to_ascii_lowercase() == b'\xff' && !b'\x0b'.is_ascii_whitespace()
    }"#,
    );
}

#[test]
fn byte_classes_and_case_conversion_agree_on_the_full_cast_domain() {
    model(
        r#"#[contract] pub fn classes(n:u32)->bool ensures { result } {
            let b=n as u8;
            let letter=b.is_ascii_lowercase() || b.is_ascii_uppercase();
            let number=b.is_ascii_digit();
            let x=b.to_ascii_lowercase();
            b.is_ascii_alphabetic()==letter &&
            b.is_ascii_alphanumeric()==(number || letter) &&
            b.is_ascii_hexdigit()==(number || (x>=b'a' && x<=b'f')) &&
            b.is_ascii_punctuation()==(b.is_ascii_graphic() && !number && !letter) &&
            b.is_ascii()==(b.is_ascii_control() || b.is_ascii_graphic() || b==b' ') &&
            b.eq_ignore_ascii_case(&b.to_ascii_uppercase()) &&
            b.eq_ignore_ascii_case(&x)
        }"#,
    );
    model(
        r#"#[contract] pub fn specials()->bool ensures { result } {
            !b'['.eq_ignore_ascii_case(&b'{') &&
            !b'\xc1'.eq_ignore_ascii_case(&b'\xe1') &&
            !b'I'.is_ascii_whitespace() && !b'\xa0'.is_ascii_whitespace() &&
            b'I'.escape_ascii().count()==1 && b'\xc9'.escape_ascii().len()==4
        }"#,
    );
    let incorrect = "#[contract] pub fn wrong(n:u32)->bool ensures { result } {
        let x=n as u8; x.eq_ignore_ascii_case(&(x ^ 32u8))
    }";
    assert!(proof_error(incorrect).contains("Verification failed"));
}

#[test]
fn byte_case_operands_run_once_in_receiver_then_argument_order() {
    let source = r#"#[contract] pub fn order()->u32 ensures { result == 12 } {
        let mut ticks=0u32;
        let same=({ticks+=1; b'Q'}).eq_ignore_ascii_case(&{ticks=ticks*10+2; b'q'});
        if same { ticks } else { 0 }
    }"#;
    model(source);
    assert!(proof_error(&source.replace("== 12", "== 21")).contains("Verification failed"));
}

#[test]
fn small_values_cannot_leak_into_public_types_or_storage() {
    for body in [
        "#[contract] pub fn f(x:u8){}",
        "#[contract] pub fn f()->i8 {0}",
        "#[contract] pub fn f(t:Option<u16>){}",
        "#[contract] pub fn f(v:Vec<u16>){}",
        "#[contract] pub fn f(t:(i16,u32)){}",
        "#[contract] pub fn f(m:Map<u32,u16>){}",
        "#[instance]static K:i8; #[contract] pub fn f(){}",
        "#[persistent]static M:Map<u8,i32>; #[contract] pub fn f(){}",
        "#[contracttype] pub struct A{pub n:i16} #[contract] pub fn f(){}",
        "#[contracttype] pub enum A{Some(u8)} #[contract] pub fn f(){}",
        "#[contractevent] pub struct E{pub n:u16} #[contract] pub fn f(){}",
        "#[contract] pub fn f()->Val { 1u8 as Val }",
        "#[contract] pub fn f(v:Val)->i32 { v as i16 as i32 }",
        "use soroban_sdk::{contract,contractimpl,Address,Env,Symbol,Vec}; #[contract] pub struct C; #[contractimpl]impl C{pub fn f(e:Env,a:Address,s:Symbol)->u32{e.invoke_contract::<u8>(&a,&s,Vec::new(&e)) as u32}}",
    ] {
        let err=diagnostic(body);
        assert!(err.contains("local Rust values"),"{body} - {err}");
    }
    for (expr, err) in [
        ("b'a'.escape_ascii().bogus()", "escaped byte"),
        ("b'a'.escape_ascii().nth()", "expects 1"),
        ("b'x'.is_ascii_other()", "is_ascii_other"),
        ("1u32.escape_ascii().count()", "expected U8"),
    ] {
        assert!(diagnostic(&format!("#[contract] pub fn wrong(){{{expr};}}")).contains(err));
    }
}
