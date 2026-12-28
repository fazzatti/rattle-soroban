//! Type, effect and checked-boundary behavior of Rust conversions.
use crate::{diagnostic, model, proof_error};

#[path = "conversions/user.rs"]
mod user;

#[path = "conversions/projections.rs"]
mod projections;

#[path = "conversions/linear.rs"]
mod linear;

#[test]
fn ordinary_integer_paths_infer_exact_error_types() {
    model(
        r#"
        use core::convert::{Infallible, TryFrom, TryInto};
        use core::num::TryFromIntError;
        type Byte = u8;
        type Narrow = Result<Byte, TryFromIntError>;
        fn read(n: u32) -> Narrow { n.try_into() }
        #[contract] pub fn convert(n:u32) -> bool ensures { result } {
            let a:Result<u8,_>=u8::try_from(n);
            let b:Result<u8,TryFromIntError>=TryFrom::try_from(n);
            let c:Result<Byte,_>=n.try_into();
            let d:Result<u8,_>=TryInto::try_into(n);
            let e=TryInto::<Byte>::try_into(n);
            let f=<Byte as TryFrom<u32>>::try_from(n);
            let g=<u32 as TryInto<Byte>>::try_into(n);
            let h:Result<u8,_>=read(n);
            let full:Result<u64,Infallible>=n.try_into();
            let wide:u64=n.into();
            let fits=n<=255;
            a.is_ok()==fits && b.is_ok()==fits && c.is_ok()==fits && d.is_ok()==fits &&
            e.is_ok()==fits && f.is_ok()==fits && g.is_ok()==fits && h.is_ok()==fits &&
            full.unwrap()==wide && wide==u64::from(n)
        }"#,
    );
}

#[test]
fn scalar_checks_distinguish_unicode_boolean_and_integer_errors() {
    model(
        r#"
        use core::{char::{CharTryFromError, TryFromCharError}, num::TryFromIntError};
        #[contract]pub fn run()->bool ensures{result}{
            let hole:Result<char,CharTryFromError>=char::try_from(0xd800u32);
            let out:Result<u8,TryFromCharError>='Ā'.try_into();
            let bad:Result<bool,TryFromIntError>=bool::try_from(-1i128);
            let hi:char=255u8.into();
            let mid=char::try_from(0x10ffffu32).unwrap();
            let raw:u128=mid.into();
            hole.is_err() && out.err().is_some() && bad.err().is_some() &&
            bool::try_from(0u128).unwrap()==false && bool::try_from(1i8).unwrap() &&
            hi=='ÿ' && u8::try_from(hi).unwrap()==255 && raw==0x10ffff
        }"#,
    );
}

#[test]
fn narrowing_needs_a_proof_before_unwrap() {
    assert!(proof_error(
        r#"
        #[contract]pub fn small(n:u32)->u32 reads{} requires{true}{
            let b:u8=n.try_into().unwrap();
            b as u32
        }"#
    )
    .contains("small"));
    let err = diagnostic("#[contract]pub fn bad(n:u32){let _=u8::from(n);}");
    assert!(err.contains("try_from"), "{err}");
}

mod matrix {
    use super::*;
    use core::fmt::{Debug, Write};
    include!("conversions/inventory.rs");

    // Native Rust supplies each expected value. Only the pointer domains
    // differ from the host: generate inputs representable on wasm32 and
    // reject outputs outside the corresponding 32-bit interval.
    fn reference<S, D: TryFrom<S> + Debug>(input: S, dst: &str) -> Option<String> {
        let value = format!("{:?}", D::try_from(input).ok()?);
        match dst {
            "usize" => {
                value.parse::<u32>().ok()?;
            }
            "isize" => {
                value.parse::<i32>().ok()?;
            }
            _ => {}
        }
        Some(value)
    }

    fn check_case(source: &mut String, dst: &str, err: &str, expected: Option<String>) {
        writeln!(
            source,
            "
            let a:Result<{dst},{err}>={dst}::try_from(x);
            let b:Result<{dst},{err}>=x.try_into();
        "
        )
        .unwrap();
        if let Some(v) = expected {
            writeln!(
                source,
                "
                let wanted:{dst}={v};
                let valid=valid && a.unwrap()==wanted && b.unwrap()==wanted;
            "
            )
            .unwrap();
            if err == "Infallible" {
                writeln!(
                    source,
                    "
                    let c:{dst}={dst}::from(x);
                    let d:{dst}=x.into();
                    let valid=valid && c==wanted && d==wanted;
                "
                )
                .unwrap();
            }
        } else {
            assert_ne!(err, "Infallible");
            source.push_str("let valid=valid && a.is_err() && b.is_err();\n");
        }
    }

    macro_rules! values {
        (bool) => {
            [false, true]
        };
        (char) => {
            ['\0', 'ÿ', 'Ā', '\u{10ffff}']
        };
        (usize) => {
            [0usize, u32::MAX as usize]
        };
        (isize) => {
            [i32::MIN as isize, i32::MAX as isize]
        };
        (u32) => {
            [0u32, 0xd800, 0x10ffff, u32::MAX]
        };
        ($t:ident) => {
            [$t::MIN, $t::MAX]
        };
    }
    macro_rules! append {
        ($src:ident,$dst:ident,Unsupported,$v:expr,$body:expr) => {};
        // These two impl families postdate the compiler's Rust 1.88
        // baseline. The separate guest probe checks the exact impls.
        ($src:ident,bool,TryFromIntError,$v:expr,$body:expr) => {
            check_case(
                $body,
                "bool",
                "TryFromIntError",
                match $v {
                    0 => Some("false".into()),
                    1 => Some("true".into()),
                    _ => None,
                },
            );
        };
        (char,usize,TryFromCharError,$v:expr,$body:expr) => {
            check_case(
                $body,
                "usize",
                "TryFromCharError",
                Some(u32::from($v).to_string()),
            );
        };
        ($src:ident,$dst:ident,$error:ident,$v:expr,$body:expr) => {
            check_case(
                $body,
                stringify!($dst),
                stringify!($error),
                reference::<$src, $dst>($v, stringify!($dst)),
            );
        };
    }

    #[test]
    fn rust_oracle_checks_all_pinned_pairs_at_target_boundaries() {
        macro_rules! row {
            ($src:ident; $($err:ident: [$($dst:ident),+],)+) => {{
                for value in values!($src) {
                    let mut body=format!("
                      use core::convert::Infallible;
                      use core::num::TryFromIntError;
                      use core::char::{{CharTryFromError,TryFromCharError}};
                      #[contract]pub fn from_{}()->bool ensures{{result}}{{
                          let x:{}={value:?}; let valid=true;
                    ",stringify!($src),stringify!($src));
                    $($(append!($src,$dst,$err,value,&mut body);)+)+
                    body.push_str("valid }");
                    model(&body);
                }
            }};
        }
        conversion_rows!(row);
    }

    #[test]
    fn every_missing_impl_is_rejected_without_falling_back_to_a_cast() {
        let mut seen = std::collections::BTreeSet::new();
        let mut accepted = 0;
        let mut rejected = 0;
        let mut check = |src: &str, dst: &str, category: &str| {
            assert!(seen.insert((src.to_string(), dst.to_string())));
            let v = match src {
                "bool" => "false",
                "char" => "'a'",
                _ => "0",
            };
            for (enabled, call) in [
                (category == "Infallible", format!("let _={dst}::from(x);")),
                (category == "Infallible", format!("let _:{dst}=x.into();")),
                (
                    category != "Unsupported",
                    format!("let _={dst}::try_from(x);"),
                ),
                (
                    category != "Unsupported",
                    format!("let _:Result<{dst},_>=x.try_into();"),
                ),
            ] {
                if enabled {
                    accepted += 1;
                } else {
                    rejected += 1;
                    let body = format!("#[contract]pub fn invalid(){{let x:{src}={v}; {call}}}");
                    let err = diagnostic(&body);
                    assert!(err.contains("conversion from"), "{body} {err}");
                }
            }
        };
        macro_rules! row {
            ($src:ident; $($err:ident: [$($dst:ident),+],)+) => {
                $($(check(stringify!($src),stringify!($dst),stringify!($err));)+)+
            };
        }
        conversion_rows!(row);
        assert_eq!(seen.len(), 14 * 14);
        assert_eq!((accepted, rejected), (482, 302));
    }
}

#[test]
fn pointer_sized_words_keep_nominal_trait_selection_across_bindings() {
    model(
        r#"
        use core::convert::Infallible;
        use core::num::TryFromIntError;
        type Index=usize;
        type Offset=isize;
        fn mirror(n:Index)->Index {n}
        fn recover(n:&usize)->Result<u32,TryFromIntError> {u32::try_from(*n)}
        #[contract]pub fn offsets()->bool ensures{result}{
            let n:Index=4294967295;
            let m=mirror(n);
            let raw:Result<u32,TryFromIntError>=m.try_into();
            let retyped:Result<Index,TryFromIntError>=u32::MAX.try_into();
            let alias:Result<u64,TryFromIntError>=u64::try_from(retyped.unwrap());
            let own:Result<Index,Infallible>=usize::try_from(n);
            let signed:Result<Offset,TryFromIntError>=u16::MAX.try_into();
            let neg=i32::try_from(-7isize).unwrap();
            let bound:Result<usize,TryFromIntError>=usize::try_from(4294967296u64);
            let plain:usize=1u16.into();
            let ok:isize=3u32.try_into().unwrap();
            raw.unwrap()==u32::MAX && recover(&n).unwrap()==u32::MAX &&
            alias.unwrap()==4294967295 && own.unwrap()==n && signed.unwrap()==65535 &&
            neg== -7 && bound.is_err() && plain==1 && ok==3 &&
            isize::try_from(2147483648u32).is_err() && usize::try_from(-1i32).is_err()
        }"#,
    );
}

#[test]
fn pointer_expressions_and_sdk_lengths_use_different_traits() {
    model(
        r#"
        use core::num::TryFromIntError as TooBig;
        use core::char::TryFromCharError as Code;
        use core::convert::Infallible;
        #[contract]pub fn sizes(env:Env)->bool ensures{result}{
            let a:Result<u32,TooBig>=u32::try_from([1u32,2,3].len());
            let b:Result<u64,TooBig>=u64::try_from(usize::MAX);
            let c:Result<i64,TooBig>=i64::try_from((-8i32) as isize);
            let x=1usize;
            let d:Result<u64,TooBig>=u64::try_from(x+1);
            let e:Result<u64,TooBig>=u64::try_from(2+x);
            let f:Result<u64,TooBig>=u64::try_from("9".parse::<usize>().unwrap());
            let g:Result<usize,Code>='π'.try_into();
            let h:Result<u32,Infallible>='π'.try_into();
            let labels=Bytes::from_slice(&env,&[7u8,8]);
            let len:Result<u64,Infallible>=labels.len().try_into();
            a.unwrap()==3 && b.unwrap()==4294967295 && c.unwrap()== -8 &&
            d.unwrap()==2 && e.unwrap()==3 && f.unwrap()==9 &&
            g.unwrap()==960 && h.unwrap()==960 && len.unwrap()==2
        }"#,
    );
}

#[test]
fn qualified_conversions_callbacks_and_aliases_respect_the_declared_source() {
    model(
        r#"
        use core::convert::{Into as Lift, From as Extend, TryInto as Check, TryFrom as Test};
        use core::num::TryFromIntError;
        type Byte=u8;
        #[contract]pub fn names()->bool ensures{result}{
            let n:u16=Extend::<u8>::from(4);
            let x:u32=Lift::into(n);
            let a:Result<Byte,TryFromIntError>=Test::<u32>::try_from(x);
            let b=Check::<Byte>::try_into(x);
            let c=<Byte>::try_from(4u16);
            let d:Result<u8,_>=TryFrom::<_>::try_from(4u16);
            let e=Some(2u8).map(u32::from).unwrap();
            let f=Some(400u32).map(u8::try_from).unwrap();
            let g:Option<u32>=Some(7u16).map(Into::<u32>::into);
            let h:Option<u8>=x.try_into().ok();
            let i:u8=x.try_into().expect("small");
            n==4 && x==4 && a.unwrap()==4 && b.unwrap()==4 && c.unwrap()==4 &&
            d.unwrap()==4 && e==2 && f.is_err() && g.unwrap()==7 && h.unwrap()==4 && i==4
        }"#,
    );
}

#[test]
fn conversion_effects_run_once_and_unit_errors_retain_their_type() {
    model(
        r#"
        use core::num::{NonZeroU8, NonZeroU32, TryFromIntError};
        use core::char::{TryFromCharError, CharTryFromError};
        use core::convert::Infallible;
        fn read(x:u32)->Result<u16,TryFromIntError>{
            let y=u8::try_from(x)?;
            Ok(u16::from(y))
        }
        #[contract]pub fn check()->bool ensures{result}{
            let mut calls=0u32;
            let failed=u8::try_from({calls+=1;256u16});
            let n:TryFromIntError=failed.unwrap_err();
            let b:TryFromIntError=bool::try_from({calls+=1;2u8}).unwrap_err();
            let c:TryFromCharError=u16::try_from('🚀').unwrap_err();
            let d:CharTryFromError=char::try_from(0x110000u32).unwrap_err();
            let e:Result<NonZeroU32,Infallible>=NonZeroU32::try_from(NonZeroU8::MIN);
            let f:Result<u8,Infallible>=NonZeroU8::MIN.try_into();
            let bad:Result<u16,_>=read(256);
            calls==2 && n==b && Some(c).is_some() && Some(d).is_some() &&
            e.unwrap().get()==1 && f.unwrap()==1 && bad.err().unwrap()==n &&
            read(255).unwrap()==255
        }"#,
    );
}

#[test]
fn malformed_traits_and_error_substitutions_have_specific_diagnostics() {
    for (call, needle) in [
        ("let _=u8::try_from();", "argument"),
        ("let _=u8::try_from::<u32>(x);", "type argument"),
        ("let _=TryInto::<u16,u32>::try_into(x);", "one type"),
        ("let _=TryInto::<7>::try_into(x);", "expects a type"),
        ("let _=<u8 as TryFrom<i32>>::try_from(x);", "wrong source"),
        ("let _=Into::<Symbol>::into(x);", "name"),
        ("let _=<Symbol as TryFrom<u32>>::try_from(x);", "name"),
        ("let _:u64=x.into::<u64>();", "target annotation"),
        ("let _:u64=x.into(1);", "argument"),
        ("let _=x.try_into();", "try_into"),
        (
            "let _:Result<u8,Infallible>=x.try_into();",
            "ConversionError",
        ),
        (
            "let _:Result<u8,ConversionError>=u8::try_from(x);",
            "ConversionError",
        ),
        (
            "let _:Result<u32,TryFromIntError>=u32::try_from(x);",
            "Infallible",
        ),
        (
            "let _:Result<u8,TryFromIntError>=u8::try_from('x');",
            "TryFromCharError",
        ),
        (
            "let _:Result<char,TryFromCharError>=char::try_from(x);",
            "CharTryFromError",
        ),
        ("let _=bool::try_from(2usize);", "usize"),
        ("let _=isize::from(1u16);", "try_from"),
        ("let _=u64::from(1usize);", "try_from"),
        ("let _=u32::from(U256::from_u32(1));", "U256"),
        (
            "let _=[3u16,4].iter().map(u32::from).count();",
            "owned argument",
        ),
    ] {
        let message = diagnostic(&format!("#[contract] pub fn fail(x:u32){{{call}}}"));
        assert!(message.contains(needle), "{call} {message}");
    }
    for ty in [
        "Infallible",
        "TryFromIntError",
        "TryFromCharError",
        "CharTryFromError",
    ] {
        let error = diagnostic(&format!("#[contract]pub fn leak(e:{ty}){{}}"));
        assert!(error.contains("conversion errors are local"), "{error}");
    }
}

#[test]
fn user_error_types_can_share_a_name_with_slice_errors() {
    model(
        r#"
        #[contracttype]enum GetDisjointMutError{IndexOutOfBounds,OverlappingIndices}
        #[contract]pub fn check()->bool ensures{result}{
            let issue=GetDisjointMutError::IndexOutOfBounds;
            let code=match issue{
                GetDisjointMutError::IndexOutOfBounds=>7u8,
                GetDisjointMutError::OverlappingIndices=>8u8,
            };
            u32::from(code)==7
        }
    "#,
    );
}

#[test]
fn literal_inference_follows_unique_integer_sources_and_i32_fallback() {
    model(
        r#"
        use core::primitive::{u32 as Wire, usize as Index};
        const LABEL:Index=41;
        #[contract]pub fn literals()->bool ensures{result}{
            let a=char::from(65);
            let b:u8=4.into();
            let c=i8::from(-8);
            let d:Result<u8,TryFromIntError>=u8::try_from(300);
            let f=core::primitive::u64::from(-7i32 as u32);
            let index:Result<Wire,TryFromIntError>=Wire::try_from(LABEL);
            a=='A' && b==4 && c== -8 && d.is_err() &&
            f==4294967289 && index.unwrap()==41
        }"#,
    );
    for (body, reason) in [
        ("let _=char::try_from(65);", "i32"),
        ("let _=bool::try_from(-2isize);", "isize"),
        (
            "let _=U256::from(true);",
            "expected U256 or a shared reference",
        ),
        ("let _:u8=1u32.try_into();", "try_into"),
        ("let _=u16::from(-4);", "i32"),
    ] {
        let error = diagnostic(&format!("#[contract]pub fn fail(){{{body}}}"));
        assert!(error.contains(reason), "{body} {error}");
    }
}

#[test]
fn inferred_residuals_preserve_infallibility_and_private_pointer_results() {
    model(
        r#"
        use core::num::TryFromIntError;
        type Index=usize;
        type IndexResult=Result<Index,TryFromIntError>;
        fn index(n:u32)->IndexResult { n.try_into() }
        fn direct(n:u32)->IndexResult { return n.try_into(); }
        fn byte(n:u32)->Result<u16,TryFromIntError>{
            let small:u8=n.try_into()?;
            let wide:u16=small.try_into()?;
            Ok(wide)
        }
        fn short(n:u32)->Option<u16>{
            let byte:u8=n.try_into().ok()?;
            Some(u16::from(byte))
        }
        fn sum(n:u32)->Result<usize,TryFromIntError>{
            let size:usize=n.try_into()?;
            Ok(size)
        }
        #[contract]pub fn fields(n:u32)->bool requires{true} ensures{result}{
            let pos=index(n);
            let widened:Result<u64,TryFromIntError>=u64::try_from(pos.unwrap());
            let f:IndexResult={n.try_into()};
            let packed:Result<u8,_>=(n.try_into());
            let fits=n<=255;
            widened.unwrap()==n as u64 && f.unwrap()==n as usize &&
            direct(n).unwrap()==n as usize && sum(n).unwrap()==n as usize &&
            byte(n).is_ok()==fits && short(n).is_some()==fits &&
            packed.is_ok()==fits
        }"#,
    );
    let wrong = diagnostic(
        r#"
        fn fail(n:u32)->Result<u8,TryFromIntError>{
            let c=char::try_from(n)?;
            u8::try_from(c)
        }
        #[contract]pub fn entry()->u32{0}
    "#,
    );
    assert!(wrong.contains("same error type"), "{wrong}");
}

#[test]
fn invalid_result_and_option_return_types_do_not_infer_a_pointer_payload() {
    for bad in ["Result", "Option<1>"] {
        let message = diagnostic(&format!(
            "fn convert(n:u32)->{bad}{{n.try_into()}} #[contract]pub fn entry()->u32{{0}}"
        ));
        assert!(
            message.contains("type") || message.contains("Option"),
            "{bad}: {message}"
        );
    }
}
