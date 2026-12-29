use crate::{diagnostic, model, proof_error};

#[test]
fn four_byte_utf8_keeps_the_original_view_and_evaluates_both_arguments_once() {
    model(
        r#"#[contract] pub fn run()->bool ensures { result } {
            let mut order = 0u32;
            let n = core::str::from_utf8(&{
                order = order * 10 + 1;
                0x61e282acu32.to_be_bytes()
            }).unwrap_or({ order = order * 10 + 2; "" }).len();
            let fallback = str::from_utf8(&0x80abcdefu32.to_be_bytes())
                .unwrap_or({ order = order * 10 + 3; "bad" }).len();
            n == 4 && fallback == 3 && order == 123
        }"#,
    );
    model(
        r#"#[contract] pub fn run(x:u32)->bool ensures { result == ((x & 255) < 128) } {
            let row = [b'X', 0xc2, 0xa2, x as u8];
            str::from_utf8(&row).is_ok()
        }"#,
    );
}

#[test]
fn four_byte_utf8_reports_the_first_malformed_chunk_or_truncated_tail() {
    model(
        r#"#[contract] pub fn run()->bool ensures { result } {
            let short = str::from_utf8(&[b'x', 0xf0, 0x90, 0x80]).unwrap_err();
            let low = str::from_utf8(&[b'x', 0xe0, 0x9f, 0x80]).unwrap_err();
            let end = str::from_utf8(&[0xf0u8, 0x90, 0x80, b'z']).unwrap_err();
            short.valid_up_to() == 1 && short.error_len().is_none() &&
            low.valid_up_to() == 1 && low.error_len() == Some(1) &&
            end.valid_up_to() == 0 && end.error_len() == Some(3)
        }"#,
    );
    for claim in ["err.error_len().is_none()", "err.valid_up_to() == 0"] {
        let body = format!(
            r#"#[contract] pub fn run()->bool ensures {{ result }} {{
                let err = str::from_utf8(&[b'X', 0xed, 0xa0, 0x80]).unwrap_err();
                {claim}
            }}"#
        );
        assert!(proof_error(&body).contains("run"));
    }
}

#[test]
fn four_byte_utf8_does_not_promote_a_short_view_or_drop_mutable_writeback() {
    model(
        r#"#[contract] pub fn run()->bool ensures { result } {
            let data = [b'a', b'b', b'c', 0xff];
            let short = str::from_utf8(&data[..3]).unwrap();
            let mut row = [b'R', b'U', b'S', b'T'];
            let s = str::from_utf8_mut(&mut row).unwrap();
            s.make_ascii_lowercase();
            short == "abc" && row[0] == b'r' && row[3] == b't'
        }"#,
    );
}

#[test]
fn utf8_diagnostics_distinguish_bad_bytes_from_a_missing_suffix() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let a=core::str::from_utf8(&[b'x',0xe2,0x82,b'$']).unwrap_err();
        let b=str::from_utf8(&[0xe2,0x82]).unwrap_err();
        let c=str::from_utf8(&[0xf5]).unwrap_err();
        a.valid_up_to()==1&&a.error_len()==Some(2)&&b.valid_up_to()==0&&b.error_len().is_none()&&c.error_len()==Some(1)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let s:&str=str::from_utf8(b"h\xc3\xa9").unwrap();
        let empty=str::from_utf8(&[65;0]).unwrap();
        let d=str::from_utf8(&[0xc2,0x7f]).unwrap_err();
        s=="hé" && s.as_bytes()[1]==195 && empty.is_empty() && d.error_len()==Some(1)
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->bool ensures{result == ((n & 255)<128)}{
        let b=[n as u8];
        str::from_utf8(&b).is_ok()
    }"#,
    );
    assert!(proof_error(
        "#[contract] pub fn run()->bool ensures{result}{str::from_utf8(b\"\\xff\").is_ok()}"
    )
    .contains("run"));
}

#[test]
fn ascii_inside_an_unfinished_scalar_is_the_next_chunks_first_byte() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let bytes=[b'A',0xe0,0xa0,b'/',b'B'];
        let bad=str::from_utf8(&bytes).unwrap_err();
        let mut chunks=bytes.utf8_chunks();
        let first=chunks.next().unwrap();
        let rest=chunks.next().unwrap();
        bad.valid_up_to()==1 && bad.error_len()==Some(2) &&
        first.valid()=="A" && first.invalid().len()==2 &&
        rest.valid()=="/B" && rest.invalid().is_empty() && chunks.next().is_none()
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let all=str::from_utf8(b"A\xf0\x9f\x9a\x80!\xc3\xa9").unwrap();
        let short=str::from_utf8(b"A\xf0\x9f").unwrap_err();
        let trail=str::from_utf8(b"A\xc3\xa9B\x80").unwrap_err();
        all=="A🚀!é" && short.valid_up_to()==1 && short.error_len().is_none() &&
        trail.valid_up_to()==4 && trail.error_len()==Some(1)
    }"#,
    );
}

#[test]
fn a_slice_checks_both_utf8_boundaries_and_closed_end_overflow() {
    model(
        r#"#[contract]pub fn run(n:u32)->bool ensures{result == (n==0||n==1||n==5||n==7)}{
        let s="a🚀é";
        s.get(..n as usize).is_some()&&str::is_char_boundary(s,n as usize)
    }"#,
    );
}
#[test]
fn checked_halves_preserve_their_bytes() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let s="a🚀é";
        let (a,b)=s.split_at(1);
        let r=s.split_at_checked(5).unwrap();
        s.get(2..5).is_none()&&s.get(..=usize::MAX).is_none()&&s.split_at_checked(9).is_none()&&
        a=="a"&&b=="🚀é"&&r.1=="é"&&s.get(1..=4).unwrap()=="🚀"&&&s[5..]=="é"
    }"#,
    );
}
#[test]
fn split_panics_when_inside_a_scalar() {
    model(
        r#"#[contract]pub fn run(n:u32)->u32 traps_if{n==1||n>2} ensures{result==n}{
        let s="ö";
        s.split_at(n as usize).0.len() as u32
    }"#,
    );
}
#[test]
fn rounding_boundaries_saturates_and_checks_three_trails() {
    model(
        r#"#[contract]pub fn run(n:u32)->bool ensures{result}{
        let s="🚀x";
        let i=n as usize;
        let floor=s.floor_char_boundary(i);
        let ceil=s.ceil_char_boundary(i);
        floor==(if i<4 {0}else if i==4 {4}else{5})&&ceil==(if i==0 {0}else if i<=4 {4}else{5})
    }"#,
    );
}
#[test]
fn text_comparison_and_ascii_trimming_preserve_multibyte_content() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let s=" \téA\n";
        s.trim_ascii().eq_ignore_ascii_case("éa") && s.trim_ascii_start()=="éA\n" &&
        s.trim_ascii_end()==" \téA"&&"abc"!="ABC"&&"a" < "b"&&"c" > "aa"&&"λ" <= "λ"&&"éA" >= "é" &&
        !s.is_ascii()&&" \n".trim_ascii().is_empty()
    }"#,
    );
}
#[test]
fn text_methods_keep_storage_and_index_types_separate() {
    for (s, msg) in [
        ("str::from_utf8(&[2u32]);", "expected U8"),
        ("str::from_utf8(8u32);", "slice of bytes"),
        ("let s:&str=17u32;", "local str"),
        ("str::len();", "str function"),
        ("let b=\"hello\"[3];", "UTF-8 method"),
        ("let b=\"x\" + \"y\";", "invalid operation"),
        ("let b=\"x\"==1;", "local str"),
        (
            "str::from_utf8(b\"a\").unwrap_err().other();",
            "UTF-8 method",
        ),
    ] {
        let e = diagnostic(&format!("#[contract]pub fn run(){{{s}}}"));
        assert!(e.contains(msg), "{s} {e}");
    }
}

#[test]
fn case_changes_stay_in_the_borrowed_text_window() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut raw=[91u8,0xc3,0xa9,b'a',b'B',93];
        let s:&mut str=core::str::from_utf8_mut(&mut raw[1..5]).unwrap();
        s.make_ascii_uppercase();
        let ok=s.get_mut(..1).is_none();
        s.get_mut(3..).unwrap().make_ascii_lowercase();
        ok&&raw[0]==91&&raw[1]==195&&raw[2]==169&&raw[3]==65&&raw[4]==98&&raw[5]==93
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut raw=[b'a',b'B'];
        let s=str::from_utf8_mut(&mut raw).expect("ascii");
        let (left,right)=s.split_at_mut(1);
        left.make_ascii_uppercase();
        right.make_ascii_lowercase();
        raw[0]==65 && raw[1]==98
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut raw=[0u8;5];
        let text='x'.encode_utf8(&mut raw[1..]);
        let part=&mut text[..1];
        part.make_ascii_uppercase();
        let mut error=[0xffu8];
        let e=str::from_utf8_mut(&mut error).unwrap_err();
        e.error_len()==Some(1)&&raw[0]==0 &&raw[1]==88&&raw[2]==0
    }"#,
    );
    for (s, msg) in [
        ("let mut s=\"a\";s.make_ascii_uppercase();", "exclusive"),
        (
            "let mut raw=[1u32];str::from_utf8_mut(&mut raw);",
            "byte buffer",
        ),
        (
            "let mut raw=[1u8];let s=str::from_utf8_mut(&mut raw).unwrap();s.get_mut(0).unwrap();",
            "byte range",
        ),
    ] {
        let err = diagnostic(&format!("#[contract] pub fn run(){{{s}}}"));
        assert!(err.contains(msg), "{s} {err}");
    }
}

#[test]
fn utf8_traversals_preserve_byte_indices_when_reversed() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let s="a🚀é";
        let back=s.char_indices().rev().next().unwrap();
        let forward=s.char_indices().nth(1).unwrap();
        let h=s.chars().size_hint();
        back.0==5&&back.1=='é'&&forward.0==1&&forward.1=='🚀'&&
        s.bytes().next()==Some(b'a')&&s.bytes().rev().next()==Some(0xa9)&&s.bytes().len()==7&&
        s.chars().next_back()==Some('é')&&s.chars().count()==3&&h.0==2&&h.1==Some(7)
    }"#,
    );
}
#[test]
fn utf8_traversal_to_supplementary_units() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let s="a🚀";
        let h=s.encode_utf16().size_hint();
        let mut v=s.encode_utf16();
        h.0==2&&h.1==Some(5)&&v.next()==Some(97)&&v.next()==Some(0xd83d)&&v.next()==Some(0xde80)&&v.next().is_none()
    }"#,
    );
}
#[test]
fn utf8_traversal_escapes_only_initial_combining_marks() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let words="a\u{301}";
        let mut escaped="a\t".escape_debug();
        escaped.next()==Some('a')&&escaped.next()==Some('\\')&&escaped.next()==Some('t')&&escaped.next().is_none()&&
        words.escape_debug().last()==Some('\u{301}')&&words.escape_debug().count()==2&&
        "\u{301}".escape_debug().nth(1)==Some('u')&&"Æ".escape_default().nth(3)==Some('c')&&
        " ".escape_unicode().next()==Some('\\')&&"".escape_default().last().is_none()
    }"#,
    );
}
#[test]
fn str_adapters_check_direction_and_type_arguments() {
    for (v, e) in [
        ("\"x\".encode_utf16().rev().count()", "forward"),
        ("\"x\".escape_unicode().next_back()", "forward"),
        ("\"x\".escape_debug::<char>().next()", "without type"),
        ("\"x\".chars::<u32>().count()", "type arguments"),
    ] {
        let out = diagnostic(&format!("#[contract]pub fn run(){{{v};}}"));
        assert!(out.contains(e), "{v} {out}");
    }
}

#[test]
fn direct_seeks_match_complete_sequences_and_preserve_large_misses() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let s="a𐀀";
        let (l,h)=str::split_at(s,1);
        let m=str::split_at_checked(s,5).unwrap();
        let k=s.char_indices().nth_back(0).unwrap();
        s.bytes().rev().nth(2)==Some(144)&&s.bytes().nth(1)==Some(240)&&
        s.chars().nth(1)==Some('𐀀')&&s.chars().nth(usize::MAX).is_none()&&
        k.0==1&&k.1=='𐀀'&&s.encode_utf16().nth(2)==Some(0xdc00)&&
        m.1.is_empty()&&l=="a"&&h=="𐀀"
    }"#,
    );
    for (s,msg) in [
        ("\"s\".encode_utf16().nth_back(1);","forward"),
        ("\"s\".as_bytes().chars().nth(1);","local str"),
        ("let mut a=[97u8];let s=str::from_utf8_mut(&mut a).unwrap();s.get_mut(0..).unwrap().make_ascii_lowercase(2);","expects"),
    ]{
        let error=diagnostic(&format!("#[contract] pub fn run(){{{s}}}"));
        assert!(error.contains(msg),"{s} {error}");
    }
}
