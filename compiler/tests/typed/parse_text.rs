use crate::{diagnostic, model, proof_error};

#[test]
fn integer_literals_select_the_target_width_and_report_exact_failures() {
    model(
        r#"
    use core::num::{IntErrorKind, NonZeroI8, ParseIntError};
    use core::str::FromStr;
    #[contract]pub fn edges()->bool ensures{result}{
        let narrow:Result<i8,ParseIntError>="-128".parse();
        let one:Result<u8,_>="+1".parse();
        let invalid:Result<u32,_>="nan".parse();
        let two:u16="2".parse().unwrap();
        let three:i16="3".parse().expect("three");
        let four:Result<u64,ParseIntError>=FromStr::from_str("4");
        let five:i64="5".parse().unwrap_or_default();
        let six=i32::from_str("6").unwrap();
        let top="340282366920938463463374607431768211455".parse::<u128>().unwrap();
        let low="-170141183460469231731687303715884105728".parse::<i128>().unwrap();
        let under="-129".parse::<i8>().unwrap_err();
        let over="256".parse::<u8>().unwrap_err();
        let zero=NonZeroI8::from_str("-0").unwrap_err();
        narrow.unwrap()== -128 && one.unwrap()==1 && two==2 && three==3 && four.unwrap()==4 &&
          five==5 && six==6 && top==u128::MAX && low==i128::MIN &&
          under.kind()==&IntErrorKind::NegOverflow && *over.kind()==IntErrorKind::PosOverflow &&
          zero.kind()==&IntErrorKind::Zero && "".parse::<u32>().unwrap_err().kind()==&IntErrorKind::Empty &&
          invalid.unwrap_err().kind()==&IntErrorKind::InvalidDigit &&
          i8::from_str_radix("80",16).unwrap_err()==over &&
          "4294967296".parse::<usize>().is_err() && "2147483648".parse::<isize>().is_err()
    }"#,
    );
}

#[test]
fn parsed_error_kinds_support_patterns_and_local_signatures() {
    model(
        r#"
   use core::num::{IntErrorKind as Kind, ParseIntError};
   fn classify(e:ParseIntError)->u32{
       match e.kind() {
           Kind::Empty=>1,
           &Kind::InvalidDigit=>2,
           Kind::PosOverflow=>3,
           Kind::NegOverflow=>4,
           Kind::Zero=>5,
           _=>99
       }
   }
   fn over()->Result<u8, ParseIntError> { "256".parse() }
   #[contract]pub fn errors()->bool ensures{result}{
       let a="".parse::<u8>().unwrap_err();
       let b=" 2".parse::<i8>().unwrap_err();
       let c=over().unwrap_err();
       let d="-129".parse::<i8>().unwrap_err();
       let e="0".parse::<NonZeroU8>().unwrap_err();
       let kinds=[*a.kind(),*e.kind()];
       classify(a)==1 && classify(b)==2 && classify(c)==3 && classify(d)==4 && classify(e)==5 &&
           kinds[0]==Kind::Empty && kinds[1]==Kind::Zero
   }"#,
    );
}

#[test]
fn booleans_and_single_scalars_are_exact_utf8_values() {
    model(
        r#"
   use core::str::{FromStr, ParseBoolError};
   use core::char::ParseCharError;
   #[contract]pub fn exact()->bool ensures{result}{
       let yes:Result<bool,ParseBoolError>="true".parse();
       let no:Result<bool,ParseBoolError>=bool::from_str("false");
       let success:Result<char,ParseCharError>=char::from_str("🚀");
       let empty="".parse::<char>().unwrap_err();
       let too_many="é".parse::<char>().unwrap_err();
       yes.unwrap() && !no.unwrap() && success.unwrap()=='🚀' && empty!=too_many &&
         "é".parse::<char>().unwrap()=='é' && "a".parse::<char>().unwrap()=='a' &&
         "€".parse::<char>().unwrap()=='€' && "True".parse::<bool>().is_err() &&
         "true ".parse::<bool>().is_err() && "FALSE".parse::<bool>().is_err() &&
         "0".parse::<bool>().unwrap_err()=="1".parse::<bool>().unwrap_err()
   }"#,
    );
}

#[test]
fn decimal_words_read_validated_bytes_and_preserve_first_error() {
    model(
        r#"
   use core::num::IntErrorKind;
   #[contract]pub fn cases()->bool ensures{result}{
       let empty="";
       let plus="+";
       let minus="-";
       let low="-128";
       let over="-129";
       let high="255";
       let bad="99a";
       let later="256x";
       let zero="-00";
       let signed="+02";
       let unsigned="-0";
       let width=core::str::from_utf8(b"48").unwrap();
       empty.parse::<u8>().unwrap_err().kind()==&IntErrorKind::Empty &&
       plus.parse::<i8>().is_err() && minus.parse::<i8>().is_err() &&
       low.parse::<i8>().unwrap()==i8::MIN && high.parse::<u8>().unwrap()==u8::MAX &&
       over.parse::<i8>().unwrap_err().kind()==&IntErrorKind::NegOverflow &&
       bad.parse::<u8>().unwrap_err().kind()==&IntErrorKind::InvalidDigit &&
       later.parse::<u8>().unwrap_err().kind()==&IntErrorKind::PosOverflow &&
       zero.parse::<NonZeroI16>().unwrap_err().kind()==&IntErrorKind::Zero &&
       signed.parse::<NonZeroU64>().unwrap().get()==2 && unsigned.parse::<u32>().is_err() &&
       width.parse::<u128>().unwrap()==48 && width.parse::<i128>().unwrap()==48
   }"#,
    );
}

#[test]
fn one_ascii_digit_accepts_exactly_zero_through_nine() {
    let body = r#"
   #[contract]pub fn digit(n:u32)->Option<u32>
     ensures{result.is_some()==((n&255)>=48&&(n&255)<=57)}
     ensures{result.is_none()||result.unwrap()==(n&255)-48}{
       let b=[n as u8];
       str::from_utf8(&b).ok()?.parse::<u32>().ok()
   }"#;
    model(body);
    assert!(proof_error(&body.replace("<=57", "<=58")).contains("digit"));
}

#[test]
fn parse_annotations_and_wire_boundaries_are_checked() {
    for (body,why) in [
   ("let _=\"2\".parse();","specify the parsed type"),
   ("let _=\"2\".parse::<u32,i8>();","one destination type"),
   ("let _=\"2\".parse::<U256>();","Rust primitive integer"),
   ("let _=1u32.parse::<char>();","string literal or local str"),
   ("let _=1u32.parse::<u32>(3);","parse"),
   ("let _=i32::from_str_radix(\"1\",10u8);","radix must be u32"),
   ("let _=Some(\"\".parse::<u32>().unwrap_err()).map(ParseIntError::kind);","wrong reference depth"),
   ("let _:Result<u32,ParseBoolError>=\"2\".parse();","expected LocalResult"),
   ("let e=\"\".parse::<i32>().unwrap_err();let _=match e.kind(){IntErrorKind::Other=>1,_=>0};","IntErrorKind variant"),
 ]{
   let err=diagnostic(&format!("#[contract]pub fn bad(){{{body}}}"));
   assert!(err.contains(why),"{body}: {err}");
 }
    let err = diagnostic("#[contract]pub fn bad(e:ParseIntError){}");
    assert!(
        err.contains("parse errors and their kinds are local"),
        "{err}"
    );
}
#[test]
fn read_booleans_and_scalars_from_locals() {
    for (input, expression) in [
        ("true", "s.parse::<bool>().unwrap()"),
        ("false", "!s.parse::<bool>().unwrap()"),
        ("False", "s.parse::<bool>().is_err()"),
        ("", "s.parse::<char>().is_err()"),
        ("a", "s.parse::<char>().unwrap()=='a'"),
        ("ab", "s.parse::<char>().is_err()"),
        ("🚀", "s.parse::<char>().unwrap()=='🚀'"),
    ] {
        model(&format!(
            "#[contract]pub fn local()->bool ensures{{result}}{{let s={input:?};{expression}}}"
        ));
    }
}
#[test]
fn field_reader_proves_valid_and_invalid_prefixes() {
    let guest = include_str!("../parity/parsing/contract.rt");
    let (_, source) = guest.split_once("#![soroban]").unwrap();
    model(source);
}
#[test]
fn import_aliases_and_fallible_helpers_preserve_kinds_and_word_sizes() {
    model(
        r#"
        use core::num::{ParseIntError as ErrorNumber,IntErrorKind::{Empty,InvalidDigit as Bad,PosOverflow,NegOverflow,Zero}};
        use core::str::FromStr;
        type Port=u16;
        fn read()->Result<usize,ErrorNumber>{
            let value:usize="65535".parse()?;
            Ok(value)
        }
        fn min()->Result<isize,ErrorNumber>{"-2147483648".parse()}
        fn error(code:ErrorNumber)->u32{
            match ErrorNumber::kind(&code){
                Empty=>1,Bad=>2,PosOverflow=>3,NegOverflow=>4,Zero=>5,_=>0
            }
        }
        #[contract]pub fn readouts()->bool ensures{result}{
            let a:Result<usize,_>="4294967295".parse();
            let b:Result<isize,_>="+2147483647".parse();
            let port=Port::from_str("8080").unwrap();
            let raw=str::parse::<i16>("-42").unwrap();
            let err="-129".parse::<i8>().unwrap_err();
            error(err.clone())==4 && *ErrorNumber::kind(&err)==NegOverflow && port==8080 &&
                raw== -42 && read().unwrap()==65535 && min().unwrap()==i32::MIN &&
                a.unwrap()==u32::MAX && b.unwrap()==i32::MAX
        }"#,
    );
}
#[test]
fn dynamic_radix_distinguishes_signs_invalid_digits_overflow_and_bad_bases() {
    for (text, base, expected) in [
        ("ff", 16, "255"),
        ("+Ff", 16, "255"),
        ("-80", 16, "-128"),
        ("+7f", 16, "127"),
        ("Z", 36, "35"),
        ("z", 36, "35"),
        ("101", 2, "5"),
    ] {
        let ty = if text.starts_with('-') { "i8" } else { "u8" };
        model(&format!(
            r#"#[contract]pub fn exact()->bool ensures{{result}}{{
          let text={text:?};
          let base={base}u32;
          {ty}::from_str_radix(text,base).unwrap()=={expected} &&
          {ty}::from_str_radix(text,{base}).unwrap()=={expected}
        }}"#
        ));
    }
    for (text, base, kind) in [
        ("0x1", 16, "InvalidDigit"),
        ("z", 35, "InvalidDigit"),
        ("+", 16, "InvalidDigit"),
        ("", 16, "Empty"),
        ("80", 16, "PosOverflow"),
        ("-81", 16, "NegOverflow"),
        ("7f?", 16, "InvalidDigit"),
        ("80?", 16, "PosOverflow"),
        ("~", 36, "InvalidDigit"),
    ] {
        model(&format!(
            r#"#[contract]pub fn reject()->bool ensures{{result}}{{
          let text={text:?};
          let base={base}u32;
          i8::from_str_radix(text,base).unwrap_err().kind()==&IntErrorKind::{kind}
        }}"#
        ));
    }
    model(
        r#"#[contract]pub fn decode(radix:u32)->Option<u32>
        traps_if{radix<2||radix>36}
        ensures{result.is_some()==(radix>10)}
        ensures{result.is_none()||result.unwrap()==10}{
        u32::from_str_radix("A",radix).ok()
    }"#,
    );
}

#[test]
fn wide_radix_cutoffs_allow_signed_min_and_unsigned_max() {
    for (t, hex, end) in [
        ("i16", "-8000", "MIN"),
        ("u16", "FFFF", "MAX"),
        ("i32", "-80000000", "MIN"),
        ("u32", "FFFFFFFF", "MAX"),
        ("i64", "-8000000000000000", "MIN"),
        ("u64", "FFFFFFFFFFFFFFFF", "MAX"),
        ("i128", "-80000000000000000000000000000000", "MIN"),
        ("u128", "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF", "MAX"),
    ] {
        model(&format!(
            r#"#[contract]pub fn cutoff()->bool ensures{{result}}{{
            let text={hex:?};
            let base=16u32;
            {t}::from_str_radix(text,base).unwrap()=={t}::{end}
        }}"#
        ));
    }
}

#[test]
fn named_callbacks_and_qualified_parsers_use_the_receiver_once() {
    model(
        r#"
    use core::num::{NonZeroU16,ParseIntError,IntErrorKind};
    use core::str::FromStr;
    #[contract]pub fn fields()->bool ensures{result}{
        let n = <u8 as FromStr>::from_str("10").unwrap();
        let pass=Some("42").map(str::parse::<u32>).unwrap().unwrap();
        let fail=Some("0").map(NonZeroU16::from_str).unwrap().unwrap_err();
        let b=Some("true").map(<bool as FromStr>::from_str).unwrap().unwrap();
        let v=Some("-1").map(i32::from_str).unwrap().unwrap();
        let hex:Result<i8,_>=i8::from_str_radix("15",16);
        let c:Result<char,_>=char::from_str("ℝ");
        let inferred:Result<bool,_>=str::parse("false");
        let sign:Option<Result<i8,ParseIntError>>=Some("+1").map(FromStr::from_str);
        n==10 && pass==42 && *ParseIntError::kind(&fail)==IntErrorKind::Zero &&
            b && v== -1 && hex.unwrap()==21 && c.unwrap()=='ℝ' &&
            !inferred.unwrap() && sign.unwrap().unwrap()==1
    }"#,
    );
}

#[test]
fn a_fallible_conversion_does_not_infer_a_parse_int_error() {
    model(
        r#"
        use core::num::NonZeroU32;
        #[contract]pub fn nonzero(n:u32)->Option<u32>
          ensures{result.is_some()==(n!=0)}
          ensures{result.is_none() || result.unwrap()==n}
        {
            let conversion:Result<NonZeroU32,_>=NonZeroU32::try_from(n);
            let alias:Result<NonZeroU32,_>=conversion;
            alias.ok().map(NonZeroU32::get)
        }"#,
    );
    let message = diagnostic(
        r#"#[contract]pub fn invalid(){
        let value:Result<u32,_>=(true)(1);
    }"#,
    );
    assert!(message.contains("expected a name"), "{message}");
}
