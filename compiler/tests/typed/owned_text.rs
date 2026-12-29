//! Local UTF-8 ownership, mutation and ABI boundaries.
use crate::{diagnostic, model, proof_error};

#[test]
fn edits_use_utf8_byte_offsets_and_original_boundaries() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn edit()->bool ensures{result}{
            let mut line=String::new();
            line.push('é');
            line.push_str("ti");
            line.insert(2,'🚀');
            line.insert_str(0,"go ");
            let words=line.split_off(9);
            let icon=line.remove(5);
            let mark=line.pop().unwrap();
            line.replace_range(0..2,"done");
            line.extend_from_within(0..=3);
            line.truncate(100);
            let before=line.clone();
            line.truncate(5);
            let ok=icon=='🚀' && words=="ti" && mark=='é' && before=="done done" && line=="done ";
            line.clear();
            ok && line.is_empty() && line.pop().is_none()
        }"#,
    );
}

#[test]
fn text_and_character_conversions_do_not_change_the_sdk_string_type() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::{String as Local,ToString};
        use soroban_sdk::String;
        #[contract]pub fn rendering()->bool ensures{result}{
            let mut output:Local="a".to_owned();
            output+="bc";
            let joined=output+"d";
            let from_char=Local::from('🌱');
            let no=ToString::to_string(&false);
            let more:alloc::string::String="ab".into();
            let data=more.into_bytes();
            let line=Local::default();
            joined.as_str()=="abcd" && &joined[1..3]=="bc" &&
            Local::len(&from_char)==4 && from_char.as_bytes()[0]==0xf0 &&
            'ß'.to_string()=="ß" && no=="false" && data[1]==98 && line.is_empty()
        }"#,
    );
}

#[test]
fn owned_local_strings_and_capacity_are_distinct_from_logical_length() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn room()->bool ensures{result}{
            let mut text=String::with_capacity(3);
            let initial=text.capacity();
            text.push_str("abcd");
            let grown=text.capacity();
            text.reserve(12);
            let expanded=text.capacity();
            text.shrink_to(7);
            let reduced=text.capacity();
            text.reserve_exact(20);
            let exact=text.capacity();
            let impossible=text.try_reserve(usize::MAX).is_err();
            text.try_reserve_exact(21).unwrap();
            let latest=text.capacity();
            text.shrink_to_fit();
            initial==3 && grown==8 && expanded==16 && reduced==7 &&
              exact==24 && impossible && latest==25 && text.capacity()==4 && text.len()==4
        }"#,
    );
}

#[test]
fn invalid_boundaries_never_create_an_ill_formed_string() {
    for edit in [
        "s.truncate(1);",
        "s.remove(1);",
        "s.split_off(3);",
        "s.insert_str(1,\"!\");",
        "s.remove(2);",
        "s.replace_range(1..,\"\");",
        "s.extend_from_within(..=0);",
    ] {
        let body = format!(
            r#"extern crate alloc;use alloc::string::String;
          #[contract]pub fn invalid() reads{{}}{{let mut s=String::from("é");{edit}}}"#
        );
        let err = proof_error(&body);
        assert!(err.contains("invalid"), "{edit}: {err}");
    }
}

#[test]
fn strings_do_not_bypass_abi_and_ownership_rules() {
    for (body, why) in [
        ("let _=String::from(2u32);", "String::from"),
        ("let _=String::new(1u32);", "constructor"),
        ("let _=String::from_utf8_unchecked();", "unsafe"),
        ("let mut s=String::new();s.push_str(3u32);", "expects &str"),
        ("let mut s=String::new();s.insert(0);", "mutation"),
        ("let s=String::new();s.push('x');", "mutable local"),
        (
            "let s=String::new();let b=s.into_bytes();let _=s.len();",
            "already been consumed",
        ),
        ("let s=String::new();let _=s.as_mut_vec();", "unsafe"),
        ("let _=ToString::to_string(&[2u32]);", "owned string"),
    ] {
        let e=diagnostic(&format!("extern crate alloc;use alloc::string::{{String,ToString}};#[contract]pub fn bad(){{{body}}}"));
        assert!(e.contains(why), "{body}: {e}");
    }
    let e=diagnostic("extern crate alloc;use alloc::string::String;#[contract]pub fn bad()->String{String::new()}");
    assert!(e.contains("alloc::string::String is local"), "{e}");
}

#[test]
fn conversion_errors_keep_the_original_bytes_and_offset() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::{String,FromUtf8Error};
        use alloc::vec;
        #[contract]pub fn bytes()->bool ensures{result}{
            let valid:Result<String,FromUtf8Error>=String::from_utf8(vec![0xe2,0x82,0xac]);
            let err=String::from_utf8(vec![65u8,0xc2,32]).unwrap_err();
            let one=err.as_bytes()[0];
            let why=err.utf8_error();
            let original=err.into_bytes();
            valid.unwrap()=="€" && one==65 && original.len()==3 && original[1]==0xc2 &&
                why.valid_up_to()==1 && why.error_len().unwrap()==1
        }"#,
    );
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn repair()->bool ensures{result}{
            let replaced=String::from_utf8_lossy(&[0xc2,65,0xff,0xc3]).into_owned();
            let valid=String::from_utf8_lossy(&[65u8,66]);
            replaced=="�A��" && valid.as_ref()=="AB"
        }"#,
    );
}

#[test]
fn owning_decode_distinguishes_incomplete_and_interrupted_prefixes() {
    model(
        r#"
        extern crate alloc;
        use alloc::{string::String, vec};
        #[contract]pub fn prefix(word:u32)->bool ensures{result}{
            let last=word as u8;
            match String::from_utf8(vec![0xe2u8,0x82,last]) {
                Ok(text) => last>=0x80 && last<=0xbf && text.len()==3,
                Err(error) => {
                    let why=error.utf8_error();
                    let bytes=error.into_bytes();
                    why.valid_up_to()==0 && why.error_len()==Some(2) &&
                        bytes.len()==3 && bytes[2]==last
                }
            }
        }"#,
    );
    model(
        r#"
        extern crate alloc;
        use alloc::{string::String, vec};
        #[contract]pub fn short()->bool ensures{result}{
            let error=String::from_utf8(vec![0xf0u8,0x90,0x80]).unwrap_err();
            error.utf8_error().error_len().is_none() &&
                String::from_utf8_lossy(&[0xf0u8,0x90,0x80]).as_ref()=="�"
        }"#,
    );
}

#[test]
fn utf16_pairs_and_isolated_surrogates_match_rust() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::{String,FromUtf16Error};
        #[contract]pub fn units()->bool ensures{result}{
            let valid:Result<String,FromUtf16Error>=String::from_utf16(&[65,0xd83d,0xde80]);
            let bad=String::from_utf16(&[0xd83du16,65]);
            let repaired=String::from_utf16_lossy(&[0xd83d,65,0xdc00,0xd83d]);
            valid.unwrap()=="A🚀" && bad.is_err() && repaired=="�A��"
        }"#,
    );
}

#[test]
fn owned_storage_can_be_borrowed_then_transferred() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        use alloc::boxed::Box;
        #[contract]pub fn fixed()->bool ensures{result}{
            let mut s=String::from("πA");
            let writable:&mut str=s.as_mut_str();
            let part=writable.get_mut(2..).unwrap();
            let width=part.len();
            let b:Box<str>=s.into_boxed_str();
            let n=b.len();
            let text=b.into_string();
            width==1 && n==3 && text=="πA"
        }"#,
    );
}

#[test]
fn conversion_and_unsafe_diagnostics() {
    for (body, why) in [
        ("let _=String::from_utf16(&[1u8]);", "U16"),
        ("let _=String::from_utf8_lossy(&[1u16]);", "U8"),
        ("let _=String::from_utf16(&true);", "code units"),
        (
            "let e=String::from_utf8(alloc::vec![255u8]).unwrap_err();let _=e.other();",
            "FromUtf8Error",
        ),
        (
            "let s=String::new();let b=s.into_boxed_str();let _=s.len();",
            "consumed",
        ),
        ("let s=String::new();let _=s.as_mut_str();", "mutable"),
    ] {
        let e = diagnostic(&format!(
            "extern crate alloc;use alloc::string::String;#[contract]pub fn fail(){{{body}}}"
        ));
        assert!(e.contains(why), "{body}: {e}");
    }
    let e=diagnostic("extern crate alloc;use alloc::string::FromUtf8Error;#[contract]pub fn fail(e:FromUtf8Error){}");
    assert!(
        e.contains("owned string conversion errors are local"),
        "{e}"
    );
}

#[test]
fn retain_runs_once_per_scalar_and_drain_consumes_the_complete_range() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn filter()->bool ensures{result}{
           let mut s=String::from("â3🚀8!");
           let mut calls=0u32;
           #[bounded(5)]
           s.retain(|c|{calls+=1; !c.is_ascii_digit()});
           let removed=s.drain(2..6).collect::<String>();
           let before=s.clone();
           let first=s.drain(..).next();
           calls==5 && removed=="🚀" && before=="â!" && first==Some('â') && s.is_empty()
        }"#,
    );
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn discarded()->bool ensures{result}{
           let mut text=String::from("012345");
           text.drain(..2);
           let mid:String=text.drain(1..3).collect();
           mid=="34" && text=="25"
        }"#,
    );
}

#[test]
fn leaked_and_borrowed_str_mutations_are_utf8_safe() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn promote()->bool ensures{result}{
            let mut label=String::from("okπ");
            let head=&mut label[0..2];
            #[bounded(2)]
            head.make_ascii_uppercase();
            let changed=label=="OKπ";
            let leaked:&mut str=label.leak();
            #[bounded(4)]
            leaked.make_ascii_lowercase();
            changed && leaked=="okπ"
        }"#,
    );
}

#[test]
fn invalid_drains_and_reentrant_edits_are_rejected() {
    for (edit, why) in [
        ("s.drain(0);", "byte range"),
        ("s.retain(|_|s.is_empty());", "borrowed"),
    ] {
        let e=diagnostic(&format!("extern crate alloc;use alloc::string::String;#[contract]pub fn bad(){{let mut s=String::from(\"abc\");{edit}}}"));
        assert!(e.contains(why), "{edit}: {e}");
    }
}

#[test]
fn replacement_observes_each_matching_span_and_empty_scalar_gap() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn replace()->bool ensures{result}{
            let a:String="aéé".replace("é","-");
            let b="🚀z".replacen("",".",2);
            let c="é".replace("","/");
            let d="abcd".replacen('a',"z",0);
            let f="abba".replace(|c|c=='b',"");
            a=="a--" && b==".🚀.z" && c=="/é/" && d=="abcd" && f=="aa"
        }"#,
    );
}

#[test]
fn repeating_and_ascii_folding_return_independent_owned_strings() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn copy()->bool ensures{result}{
            let a=String::from("Azπ");
            let count=3usize;
            let repeated=a.repeat(count);
            let mut upper="aß".to_ascii_uppercase();
            upper.push('!');
            repeated=="AzπAzπAzπ" && "".repeat(0).is_empty() &&
               upper=="Aß!" && "Aß".to_ascii_lowercase()=="aß" && a=="Azπ"
        }"#,
    );
}

#[test]
fn exact_capacity_and_raw_parts_follow_the_transferred_storage() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        use alloc::vec::Vec;
        #[contract]pub fn split()->bool ensures{result}{
            let mut bytes:Vec<u8>=Vec::with_capacity(16);
            bytes.push(65);
            let mut s=(#[bounded(1)] String::from_utf8(bytes)).unwrap();
            let capacity=s.capacity();
            let shared=s.as_ptr();
            let writable=s.as_mut_ptr();
            let (ptr,len,cap)=s.into_raw_parts();
            shared==ptr.cast_const() && writable==ptr && len==1 && cap==16 && capacity==16
        }"#,
    );
    let msg = proof_error(
        r#"extern crate alloc;use alloc::string::String;
      #[contract]pub fn invalid()->bool reads{} {
         let text=#[bounded(1)] String::from_utf16_lossy(&[65u16,66]);
         text.is_empty()
      }"#,
    );
    assert!(msg.contains("invalid"), "{msg}");
}

#[test]
fn sdk_and_alloc_string_imports_keep_separate_types() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        use soroban_sdk::{contract,contractimpl,Env,String as Wire};
        #[contract]pub struct Labels;
        #[contractimpl]impl Labels{
            pub fn publish(e:Env)->Wire reads{}{
                let mut line=String::from("id");
                line.push(':');
                let backup=line.to_string();
                Wire::from_str(&e,backup.as_str())
            }
        }"#,
    );
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn borrow()->bool ensures{result}{
            let mut line=String::with_capacity(2);
            line+="ab";
            let base=line.capacity();
            line+="c";
            let after=line.capacity();
            let owned=line.to_owned();
            let copied=String::from(&line);
            let b=&line[1..];
            base==2 && after==8 && copied=="abc" && owned.len()==3 && b=="bc"
        }"#,
    );
}

#[test]
fn strict_decoding_reports_an_incomplete_tail_and_lossy_empty_input() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        use alloc::vec;
        #[contract]pub fn check()->bool ensures{result}{
            let incomplete=String::from_utf8(vec![65u8,0xe2,0x82]).unwrap_err().utf8_error();
            let empty=String::from_utf8(vec![]).unwrap();
            let blank=String::from_utf8_lossy(&[0u8;0]);
            incomplete.valid_up_to()==1 && incomplete.error_len().is_none() &&
                empty.is_empty() && blank.is_empty()
        }"#,
    );
}

#[test]
fn owned_text_survives_generic_helpers_and_void_errors_stay_present() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::{String, FromUtf16Error};
        fn pass<T>(x:T)->T{x}
        #[contract]pub fn transcode()->bool ensures{result}{
            let units=&[0x41u16,0x3a3];
            let valid=String::from_utf16(units);
            let bad=String::from_utf16(&[0xdc00]);
            let present:Option<FromUtf16Error>=bad.err();
            let none=String::from_utf16(&[]).err();
            let label=pass(valid.unwrap());
            let raw=label.as_bytes();
            let repaired=#[bounded(3)] String::from_utf8_lossy(raw);
            present.is_some() && none.is_none() && repaired=="AΣ"
        }"#,
    );
}

#[test]
fn drain_collect_preserves_destination_type_and_consumes_the_range_once() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        use alloc::vec::Vec;
        #[contract]pub fn pieces()->bool ensures{result}{
            let mut value=String::from("aβc!");
            let mid:Vec<char>=#[bounded(2)] value.drain(1..4).collect::<Vec<char>>();
            let tail:String=value.drain(..).collect::<_>();
            mid.len()==2 && mid[0]=='β' && mid[1]=='c' && tail=="a!" && value.is_empty()
        }"#,
    );
    let why = diagnostic(
        r#"extern crate alloc;use alloc::string::String;
        #[contract]pub fn bad(){let mut s=String::from("a");let _=s.drain(..).collect::<String,String>();}"#,
    );
    assert!(why.contains("one destination type"), "{why}");
}

#[test]
fn contextual_sigma_skips_ignorable_marks_before_and_after_the_original_scalar() {
    // U+0345 is both Cased and Case_Ignorable. It cannot supply a
    // missing predecessor or cancel a final sigma on its own.
    for input in [
        "",
        "Σ",
        "AΣ",
        "AΣb",
        "ΣΣ",
        "AΣΣ",
        "AΣ-B",
        "A'Σ",
        "AΣ'B",
        "AΣ'!",
        "\u{0345}Σ",
        "A\u{0345}Σ",
        "AΣ\u{0345}",
        "AΣ\u{0345}B",
        "A\u{0301}Σ\u{0301}B",
        "A\u{0301}Σ\u{0301}!",
        "İΣ",
        "AΣİ",
        "aΣ\u{0301}\u{0345}B",
        "AΣ\u{0301}Σ",
        "𐐀Σ",
        "\0Σ",
        "Σ\0",
        "ßΐﬃ",
    ] {
        let rust = input.to_lowercase();
        model(&format!(
            r#"#[contract]pub fn lower()->bool ensures{{result}}{{
            let text={input:?};
            let lower=text.to_lowercase();
            lower=={rust:?}
        }}"#
        ));
    }
    let bad = proof_error(
        r#"#[contract]pub fn word()->bool ensures{result}{
       "AΣ\u{301}B".to_lowercase()=="aς\u{301}b"
    }"#,
    );
    assert!(bad.contains("word"), "{bad}");
}

#[test]
fn whole_string_case_distinguishes_scalar_iterators_and_preserves_expansions() {
    for input in ["", "ß", "ΐ", "aﬃ", "\0İ", "𐐨", "\u{0345}Σ"] {
        let rust = input.to_uppercase();
        model(&format!(
            r#"extern crate alloc;use alloc::string::String;
        #[contract]pub fn upper()->bool ensures{{result}}{{
            let text:String={input:?}.to_uppercase();
            text=={rust:?}
        }}"#
        ));
    }
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn both()->bool ensures{result}{
            let mut it='ß'.to_uppercase();
            let n='ΐ'.to_uppercase().len();
            let a="ß".to_uppercase().len();
            let s=String::from("AΣ");
            let lowered=#[bounded(2)] s.to_lowercase();
            n==3 && a==2 && it.next()==Some('S') && it.next()==Some('S')
                && lowered=="aς" && s=="AΣ"
        }"#,
    );
}

#[test]
fn boxed_utf8_changes_ownership_without_losing_bytes() {
    model(
        r#"
        extern crate alloc;
        use alloc::{boxed::Box,string::String};
        #[contract]pub fn bytes()->bool ensures{result}{
            let title:Box<str>=String::from("π").into_boxed_str();
            let mut encoded:Box<[u8]>=title.into_boxed_bytes();
            encoded[1]=0x81;
            let bytes=encoded.into_vec();
            let direct=String::from("é").into_boxed_str().into_boxed_bytes().into_vec();
            bytes.len()==2 && bytes[0]==0xcf && bytes[1]==0x81 && direct[1]==0xa9
        }"#,
    );
    for (body, why) in [
        (
            "let b=s.into_boxed_str();let _=b.into_boxed_bytes();let _=b.len();",
            "consumed",
        ),
        ("let _=String::from('X').into_boxed_bytes();", "Box<str>"),
        (
            "let _:alloc::boxed::Box<[u16]>=s.into_boxed_str().into_boxed_bytes();",
            "element type",
        ),
    ] {
        let e=diagnostic(&format!("extern crate alloc;use alloc::string::String;#[contract]pub fn invalid(){{let s=String::from(\"A\");{body}}}"));
        assert!(e.contains(why), "{body} {e}");
    }
}

#[test]
fn terminal_byte_conversion_crosses_the_sdk_boundary_only_once() {
    let count = |body: &str| {
        let source = crate::contract(&format!(
            r#"
            #[contract]pub fn render(e:Env,word:u32)->Bytes{{
                let data=word.to_be_bytes();
                let s=str::from_utf8(&data).unwrap_or("");
                {body}
            }}"#
        ));
        let wasm = crate::compile_unverified(&source).unwrap().wasm;
        let mut sections = wasmparser::Parser::new(0).parse_all(&wasm);
        sections
            .find_map(|item| match item.unwrap() {
                wasmparser::Payload::ImportSection(imports) => Some(imports.count()),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(
        count("let t=s.to_lowercase();Bytes::from_slice(&e,t.as_bytes())"),
        1
    );
    assert_eq!(
        count("let t=s.to_uppercase();Bytes::from_slice(&e,t.as_bytes())"),
        1
    );
    // The early return can bypass the terminal view and needs actual objects.
    assert!(
        count("if s.is_empty(){return Bytes::new(&e);} Bytes::from_slice(&e,s.as_bytes())") > 1
    );
    // A nonterminal view can read the private length without compacting
    // the buffer. Only the final view crosses the SDK boundary.
    assert_eq!(
        count("let t=s.to_uppercase();let _=Bytes::from_slice(&e,t.as_bytes()).len(); Bytes::from_slice(&e,t.as_bytes())"),
        1
    );
}

#[test]
fn moving_cloning_and_borrowing_have_distinct_allocation_histories() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::{String,ToString};
        #[contract]pub fn move_text()->bool ensures{result}{
            let mut owner=String::with_capacity(31);
            owner.push_str("ice");
            let cloned=String::from(&owner);
            let copy=owner.to_string();
            let name=owner.to_owned();
            let moved=String::from(owner);
            let retained=moved.capacity();
            let by_into:String=moved.into();
            let mut summary=String::new();
            summary.push_str(&cloned);
            let tag=summary+&name;
            let fresh=String::from(String::with_capacity(11));
            let another=String::from("abc").capacity();
            retained==31 && by_into.capacity()==31 &&
                cloned.capacity()==3 && copy.capacity()==3 && name.capacity()==3 &&
                fresh.capacity()==11 && another==3 && tag=="iceice"
        }"#,
    );
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn copies()->bool ensures{result}{
            let title=String::from("Å");
            let borrowed=&title;
            let other=String::from(borrowed);
            let boxed=other.into_boxed_str();
            let frozen=boxed.to_owned();
            let version=String::from(boxed);
            let bytes=String::into_bytes(version);
            let repair=String::from_utf8_lossy(&[0xffu8]);
            let owned=repair.to_owned().into_owned();
            title=="Å" && frozen.into_string()=="Å" &&
                bytes[0]==0xc3 && bytes[1]==0x85 && owned=="�"
        }"#,
    );
    for (body, why) in [
        ("let _=String::from(s);let _=s.len();", "consumed"),
        ("let _:String=s.into();let _=s.len();", "consumed"),
        ("let _:String=true.into();", "String::from"),
        ("let _=String::from(&'x');", "String::from"),
        (
            "let _=String::into_boxed_str(s);let _=s.as_bytes();",
            "consumed",
        ),
        (
            "let mut other=String::new();other.push_str(s);",
            "expects &str",
        ),
        ("let borrowed=&s;let _=borrowed.into_bytes();", "borrowed"),
    ] {
        let e=diagnostic(&format!("extern crate alloc;use alloc::string::String;#[contract]pub fn bad(){{let s=String::from(\"a\");{body}}}"));
        assert!(e.contains(why), "{body} {e}");
    }
}

#[test]
fn infallible_owned_text_parsing_and_inferred_decode_errors_stay_separate() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        use alloc::vec;
        use core::{convert::Infallible, str::FromStr};
        #[contract]pub fn read()->bool ensures{result}{
            let text="π".parse::<String>().unwrap();
            let copied:String=text.parse().unwrap();
            let parsed:Result<String,Infallible>=String::from_str("π");
            let via_trait:Result<String,_>=FromStr::from_str("π");
            let from_bytes:Result<String,_>=String::from_utf8(vec![0xff]);
            let from_units:Result<String,_>=String::from_utf16(&[0x41]);
            let units_again:Result<String,_>=from_units;
            let c=from_bytes.unwrap_err().utf8_error();
            c.error_len()==Some(1) && text==copied && parsed.unwrap()==text &&
                via_trait.unwrap()==text && units_again.unwrap()=="A"
        }"#,
    );
    for initializer in [
        "let _:Result<String,_>=true;",
        "let _:Result<String,_>=String::new();",
        "let n:Result<u32,_>=Ok(1);let _:Result<String,_>=n;",
    ] {
        let message = diagnostic(&format!(
            "extern crate alloc;use alloc::string::String;#[contract]pub fn bad(){{{initializer}}}"
        ));
        assert!(
            message.contains("expected LocalResult"),
            "{initializer} {message}"
        );
    }
}

#[test]
fn emitted_local_utf8_exports_pack_exact_bytes_across_calls() {
    use wasmi::{Caller, Engine, Linker, Module, Store};
    let body = r#"
    #[contract]pub fn lower(e:Env,n:u32)->Bytes{
        let raw=n.to_be_bytes();
        let s=str::from_utf8(&raw).unwrap_or("");
        Bytes::from_slice(&e,s.to_lowercase().as_bytes())
    }
    #[contract]pub fn upper(e:Env,n:u32)->Bytes{
        let raw=n.to_be_bytes();
        let s=str::from_utf8(&raw).unwrap_or("");
        Bytes::from_slice(&e,s.to_uppercase().as_bytes())
    }
    #[contract]pub fn tail(e:Env,n:u32,offset:u32)->Bytes{
        let raw=n.to_be_bytes();
        let suffix=&raw[(offset%5) as usize..];
        Bytes::from_slice(&e,suffix)
    }"#;
    let wasm = crate::compile_unverified(&crate::contract(body))
        .unwrap()
        .wasm;
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut store = Store::new(&engine, Vec::<u8>::new());
    let mut linker = Linker::new(&engine);
    // The only allowed host transition is bytes_new_from_linear_memory.
    // Capture the exact region passed to it. All inputs and lengths are
    // U32Val words, and the result must be that host's BytesObject.
    const RESULT: i64 = (1 << 32) | soroban_env_common::Tag::BytesObject as i64;
    linker
        .func_wrap(
            "b",
            "3",
            |mut caller: Caller<'_, Vec<u8>>, pos: i64, len: i64| {
                assert_eq!(pos as u32, 4);
                assert_eq!(len as u32, 4);
                let mut result = vec![0u8; (len >> 32) as usize];
                let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
                memory
                    .read(&caller, (pos >> 32) as usize, &mut result)
                    .unwrap();
                *caller.data_mut() = result;
                RESULT
            },
        )
        .unwrap();
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let lower = instance
        .get_typed_func::<i64, i64>(&store, "lower")
        .unwrap();
    let upper = instance
        .get_typed_func::<i64, i64>(&store, "upper")
        .unwrap();
    let tail = instance
        .get_typed_func::<(i64, i64), i64>(&store, "tail")
        .unwrap();
    let word = |n: u32| (i64::from(n) << 32) | 4;
    for i in 0..=5u32 {
        let v = 0x4181_ff03u32;
        assert_eq!(tail.call(&mut store, (word(v), word(i))).unwrap(), RESULT);
        assert_eq!(store.data(), &v.to_be_bytes()[(i % 5) as usize..]);
    }
    let scalars = ('\0'..='\u{ff}')
        .chain('\u{300}'..='\u{3ff}')
        .chain('\u{1f00}'..='\u{1fff}')
        .chain('\u{fb00}'..='\u{fb17}')
        .chain(['İ', '雪', '𐐨', char::MAX]);
    let bytes = scalars.map(|c| {
        let mut raw = [b'!'; 4];
        c.encode_utf8(&mut raw);
        raw
    });
    for raw in bytes.chain([*b"A\xce\xa3B", *b"A\xce\xa3!", *b"\xffbad", [0xff; 4]]) {
        let s = core::str::from_utf8(&raw).unwrap_or("");
        let arg = word(u32::from_be_bytes(raw));
        for (method, expected) in [(&lower, s.to_lowercase()), (&upper, s.to_uppercase())] {
            assert_eq!(method.call(&mut store, arg).unwrap(), RESULT);
            assert_eq!(store.data(), expected.as_bytes(), "{s:?}");
        }
    }
}

#[test]
fn fresh_copy_bounds_and_dynamic_edit_limits_are_checked_separately() {
    model(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn fresh()->bool ensures{result}{
            let folded=String::from("AΣ").to_lowercase();
            let mut source=String::from("a");
            source.push_str(":β");
            let first=#[bounded(4)]source.replace(':',"-");
            let prefix=#[bounded(1)]source.replacen('a',"z",1);
            let smaller=String::from("z");
            let larger=String::from("π");
            folded=="aς" && first=="a-β" && prefix=="z:β" &&
            smaller<larger && larger>smaller && smaller!=larger
        }"#,
    );
    let error = proof_error(
        r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract]pub fn underestimate()->u32 reads{}{
            let mut source=String::from("a");
            source.push_str(":b");
            let next=#[bounded(1)]source.replace(':',"-");
            next.len() as u32
        }"#,
    );
    assert!(error.contains("underestimate"), "{error}");
    for body in [
        "let s=String::new();let _=(&s).into_bytes();",
        "let s=String::new();let _=String::into_boxed_str(&s);",
    ] {
        let message = diagnostic(&format!(
            "extern crate alloc;use alloc::string::String;#[contract]pub fn fail(){{{body}}}"
        ));
        assert!(message.contains("borrowed"), "{message}");
    }
}
