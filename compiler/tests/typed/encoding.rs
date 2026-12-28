use crate::{diagnostic, model, proof_error};

#[test]
fn ascii_expansion_supports_forward_backward_and_composed_traversal() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let data=[b'A',b'\n',0xffu8];
        data.escape_ascii().count()==7&&data.escape_ascii().next()==Some(b'A')&&
        data.escape_ascii().nth(2)==Some(b'n')&&data.escape_ascii().nth_back(2)==Some(b'x')&&
        data.escape_ascii().rev().next()==Some(b'f')&&data[3..].escape_ascii().next().is_none()
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let v=[0x81u8,b'0'];
        let hint=v.escape_ascii().size_hint();
        let empty=v[..0].escape_ascii().size_hint();
        hint.0==0&&hint.1.is_none()&&empty.1==Some(0usize)&&
        v.escape_ascii().map(|x|x as u32).take(2).sum::<u32>()==212&&
        b"\'".escape_ascii().count()==2 &&
        (b'a'.escape_ascii().filter(|v|*v==b'a').count()==1)
    }"#,
    );
    assert!(proof_error(
        r#"#[contract]pub fn run()->u32 ensures{result==0}{
        [0u8,b'\"'].escape_ascii().count() as u32
    }"#
    )
    .contains("run"));
}

#[test]
fn utf8_chunks_keep_valid_and_malformed_bytes_separate() {
    for (raw, good, bad) in [
        ([65u8, 66, 67, 68], 4, 0),
        ([0xc2, 0x80, 0xe0, 0x90], 2, 1),
        ([0xf0, 0x90, 0x80, 0x80], 4, 0),
        ([0xf4, 0x90, 0x80, 0x80], 0, 1),
        ([0xed, 0xa0, 0x80, 0], 0, 1),
        ([0xf1, 0x80, 0x80, 65], 0, 3),
        ([b'a', b'b', 0xe0, 0xa0], 2, 2),
        ([b'a', 0x80, 0, 0], 1, 1),
    ] {
        let [a, b, c, d] = raw;
        model(&format!(
            r#"#[contract]pub fn run()->bool ensures{{result}}{{
            let input=[{a}u8,{b},{c},{d}];
            let first=input.utf8_chunks().next().unwrap();
            first.valid().as_bytes().len()=={good} &&
            first.invalid().len()=={bad} && first.valid().is_empty()==({good}usize==0)
        }}"#
        ));
    }
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let input=[b'a',0xc2,b'b'];
        let low=input.utf8_chunks().size_hint();
        let mut chunks=input.utf8_chunks();
        let a=chunks.next().unwrap();
        let b=chunks.next().unwrap();
        low.0==0 && low.1.is_none() && a.valid().is_ascii() && a.invalid()[0]==0xc2 &&
          b.valid().as_bytes()[0]==b'b' && chunks.next().is_none()
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let input=[0x61u8,0xed,0x80,0x80];
        input.utf8_chunks().count()==1 && input[..0].utf8_chunks().next().is_none()
    }"#,
    );
}

#[test]
fn malformed_iterator_calls_are_rejected() {
    for (expr, why) in [
        ("[0u32].utf8_chunks().count()", "slice of bytes"),
        ("[0u8].utf8_chunks().rev().count()", "forward"),
        ("[0u8].utf8_chunks::<u8>().count()", "no type arguments"),
        ("[0u8].utf8_chunks().next().unwrap().valid(1)", "UTF-8"),
        (
            "[0u8].utf8_chunks().next().unwrap().valid().into_val()",
            "UTF-8",
        ),
        ("[0u8].escape_ascii().len()", "exact"),
    ] {
        let e = diagnostic(&format!("#[contract]pub fn run(){{let _={expr};}}"));
        assert!(
            e.to_lowercase().contains(&why.to_lowercase()),
            "{expr} => {e}"
        );
    }
}

#[test]
fn reverse_escape_traversal_consumes_each_ascii_byte_in_reverse_order() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let b=[b'z',b'\n'];
        let bytes=b.escape_ascii().rev().map(|q|q as u32).fold(0u32,|v,q|v*256+q);
        bytes==0x6e5c7a && (10u32 as u8).escape_ascii().next()==Some(b'\\')
    }"#,
    );
}

#[test]
fn word_and_byte_formats_survive_a_host_boundary_and_evaluate_initializers_once() {
    model(
        r#"#[contract]pub fn run(n:u32)->(u32,u32,u32,u32) ensures{result.3==25}{
        let mut calls=0u32;
        let b=[{calls+=1;calls as u8},n as u8,b'x',3u8,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,{calls+=24;calls as u8}];
        let x=u8::from_le_bytes([b[0]]);
        let y=u16::from_le_bytes([b[0],b[24]]);
        let z=u32::from_le_bytes([b[0],b[1],b[2],b[24]]);
        (x as u32,y as u32,z,calls)
    }"#,
    );
}
