//! SDK String::from_bytes takes a Rust byte slice. Soroban String holds
//! arbitrary octets, whereas conversion to Rust str validates UTF-8.
use crate::{error, model, rejected};

#[test]
fn byte_slice_construction_preserves_octets_and_width() {
    let source = r#"
        const HEADER: &[u8] = b"\xff\0";
        #[contractimpl] impl Test {
            pub fn bytes(e:Env)->(String,String,String)
                reads {}
                ensures { result.0.len() == 2 }
                ensures { result.0 == result.1 && result.1 == result.2 }
            {
                let data: &[u8] = b"\xff\0";
                let literal = b"\xff\0";
                let _ = String::from_bytes(&e, HEADER);
                let _ = String::from_bytes(&e, &literal[..1]);
                let a = String::from_bytes(&e, data);
                let b = String::from_bytes(&e, literal);
                let c = String::from_bytes(&e, &[255,0]);
                (a,b,c)
            }
            pub fn valid(e:Env) -> (bool,bool,u32)
                reads {}
                ensures { result.0 && !result.1 && result.2 == 1 }
            {
                let bytes: &[u8] = &[195,169];
                let first = &bytes[..1];
                (str::from_utf8(bytes).is_ok(), str::from_utf8(first).is_ok(),
                 String::from_bytes(&e, first).len())
            }
        }
    "#;
    model(source);
    assert!(rejected(&source.replace("== 2", "== 1")).contains("ensures"));
}

#[test]
fn windows_check_bounds_and_evaluate_each_bound_once() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn window(e:Env, end:u32)->(u32,u32)
                reads {}
                requires { end >= 1 && end <= 4 }
                traps_if { end == 0 || end > 4 }
                ensures { result.0 == 12 && result.1 == end-1 }
            {
                let data=[0u8,97,98,99];
                let mut hits=0u32;
                let text=String::from_bytes(&e, &data[{hits+=1;1}..{hits=hits*10+2;end as usize}]);
                (hits, text.len())
            }
        }
    "#;
    model(source);
    assert!(rejected(&source.replace("== 12", "== 21")).contains("ensures"));
}

#[test]
fn fixed_dynamic_and_empty_buffers_can_be_borrowed() {
    model(
        r#"
        extern crate alloc;
        #[contractimpl] impl Test {
            pub fn words(e:Env, n:u32) -> (u32,u32,u32,u32)
                reads {}
                ensures { result.0 == 0 && result.1 == 3 && result.2 == 2 && result.3 == 2 }
            {
                let mut data=[n as u8,0u8];
                let frozen=String::from_bytes(&e, &mut data);
                let heap=alloc::vec::Vec::from(data);
                let blank = String::from_bytes(&e, &[]);
                let filled = String::from_bytes(&e, &[0;3]);
                let _ = String::from_bytes(&e, data.as_slice());
                let _ = String::from_bytes(&e, "é".as_bytes());
                let _ = String::from_bytes(&e, b"");
                (blank.len(),filled.len(),frozen.len(),String::from_bytes(&e, &heap).len())
            }
        }
    "#,
    );
}

#[test]
fn sdk_handles_and_owned_arrays_are_not_rust_slice_arguments() {
    for (arg, expected) in [
        ("&e, &b", "borrowed"),
        ("&e, fixed", "borrowed"),
        ("&e, [1u8,2]", "borrowed"),
        ("&e, a", "borrowed"),
        ("&e, a[..]", "borrowed"),
        ("&e, &wrong", "borrowed"),
        ("&e, &[&1u8]", "slice element"),
        ("&e, &[&1u8; 2]", "slice element"),
        ("&e, {let t:&[u8]=a; t}", "borrowed"),
        ("&e, &mut a", "mutable"),
        ("e, &a", "borrow"),
        ("&b, &a", "Env"),
    ] {
        let source = format!(
            "#[contractimpl] impl Test {{
                pub fn run(e:Env,b:Bytes,fixed:BytesN<2>) -> String {{
                    let a=[1u8,2]; let wrong=[1u32];
                    String::from_bytes({arg})
                }}
            }}"
        );
        let diagnostic = error(&source);
        assert!(diagnostic.contains(expected), "{arg}: {diagnostic}");
    }
}
