//! Direct calls evaluate their arguments. log! expands inside the SDK's
//! debug-assertions branch and still has to type-check for a release guest.
use crate::{error, model, rejected};

#[test]
fn static_messages_and_val_views_work_for_both_log_methods() {
    model(
        r#"
        mod labels { pub const TAG:&str="settled"; }
        use soroban_sdk::logs::Logs;
        use labels::TAG as MESSAGE;
        #[contractimpl] impl Test {
            pub fn f(e:Env, n:u32, raw:Val, switch:bool) -> u32
                reads {} ensures { result == n } {
                let logs:Logs=e.logs();
                let values=[n.into_val(&e),raw];
                let borrowed=&values;
                let slice:&[Val]=&values;
                let title:&'static str=MESSAGE;
                let alias=title;
                let choice=if switch {"in"} else {"ok"};
                Logs::add(&logs, MESSAGE, borrowed);
                Logs::log(&logs, alias, slice);
                logs.add(choice, &values[..]);
                logs.add("empty", &[]);
                logs.add("part", values.as_slice());
                logs.log(&"words", &[raw;2]);
                let from_constant=MESSAGE;
                let typed_alias:&str=from_constant;
                logs.add(typed_alias, slice);
                logs.log(from_constant, &values);
                let mut writable=[raw];
                logs.add("mut", &mut writable);
                n
            }
        }
    "#,
    );
}

#[test]
fn release_calls_evaluate_message_then_each_argument_once() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn f(e: Env, raw: Val) -> u32 reads {} ensures { result == 1234 } {
                let mut seen=0u32;
                let label:&str="audit";
                e.logs().add({seen=seen*10+1;label}, &[
                    {seen=seen*10+2;raw},
                    {seen=seen*10+3;raw}
                ]);
                let data=[raw];
                e.logs().log({ "read" }, &data[{seen=seen*10+4;0}..]);
                seen
            }
        }
    "#;
    model(source);
    assert!(rejected(&source.replace("result == 1234", "result == 2143")).contains("ensures"));
}

#[test]
fn disabled_macro_requires_a_literal_and_accepts_into_val_inputs() {
    model(
        r#"
        #[contractimpl] impl Test {
            pub fn f(e: Env,raw:Val)->u32 reads {} ensures { result == 0 } {
                let mut n=0u32;
                let message:&'static str="memo";
                let data=[1u8,2u8];
                log!(&e,"words",raw,message,&data[..],data,{n+=1;n});
                log!(e,"no words");
                n
            }
        }
    "#,
    );
}

#[test]
fn release_does_not_hide_wrong_types_or_conflicting_borrows() {
    for (expr, expected) in [
        (r#"let label="note";log!(&e,label,n);"#, "literal message"),
        (r#"log!(e,"words",n);"#, "borrow"),
        (
            r#"let values=[raw];let words:&[Val]=&values;log!(&e,"words",words);"#,
            "local",
        ),
        (
            r#"let key="first";let key=msg;e.logs().log(key,&[]);"#,
            "static",
        ),
        (
            r#"let label:&str=str::from_utf8(&[n as u8]).unwrap();e.logs().add(label,&[]);"#,
            "static",
        ),
        (r#"e.logs().add({let label=msg;label},&[]);"#, "static"),
        (r#"e.logs().add({},&[]);"#, "static"),
        (r#"e.logs().add(<u32>::MAX,&[]);"#, "static"),
        (
            r#"let label="old";e.logs().add(if let Some(label)=Some(msg){ label } else { "no" },&[]);"#,
            "static",
        ),
        (r#"e.logs().add("label",&[n]);"#, "Val"),
        (r#"e.logs().add("label",&[n;2]);"#, "Val"),
        (r#"e.logs().add("label",&[&raw;2]);"#, "Val"),
        (
            r#"let data:&[Val]=&[raw,n];e.logs().add("label",data);"#,
            "Val",
        ),
        (r#"let data:&[Val]=&[n];e.logs().add("label",data);"#, "Val"),
        (r#"e.logs().add("label",&[&raw]);"#, "Val"),
        (
            r#"let values=[raw];e.logs().add("label",values);"#,
            "borrowed",
        ),
        (
            r#"let values=[raw];e.logs().log("label",values[..]);"#,
            "borrowed",
        ),
        (
            r#"let values=[raw];e.logs().log("label",&mut values);"#,
            "mutable",
        ),
        (
            r#"let mut values=[raw];let borrow=&mut values;e.logs().add("label",&values);borrow[0]=raw;"#,
            "borrowed",
        ),
        (r#"let values=[n];e.logs().add("label",&values);"#, "Val"),
    ] {
        let src = format!(
            "#[contractimpl] impl Test {{pub fn f(e:Env,n:u32,raw:Val,msg:String){{{expr}}}}}"
        );
        let err = error(&src);
        assert!(err.contains(expected), "{expr}: {err}");
    }
}
