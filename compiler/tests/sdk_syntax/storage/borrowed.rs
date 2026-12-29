//! The write side only needs IntoVal. Read back through SDK types.
use super::*;

#[test]
fn shared_values_keep_their_wire_tags_and_evaluate_each_operand_once() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn save(e:Env, end:u32)->(String,Bytes,u32)
                reads { instance[1u32], temporary[2u32] }
                modifies { instance[1u32], temporary[2u32] }
                requires { end >= 1 && end <= 4 }
                ensures { result.0.len() == 2 && result.1.len() == end - 1 }
                ensures { result.2 == 12 }
            {
                let title:&str="é";
                let input=[0u8,195,169,255];
                let mut hits=0u32;
                let i=e.storage().instance();
                let t=e.storage().temporary();
                i.set(&1u32,&title);
                t.set::<u32,&[u8]>(&{hits+=1;2}, &&input[1..{hits=hits*10+2;end as usize}]);
                (i.get::<_,String>(&1u32).unwrap(),t.get::<_,Bytes>(&2u32).unwrap(),hits)
            }
        }"#;
    model(source);
    for wrong in [
        source.replace("== 2 &&", "== 1 &&"),
        source.replace("== end - 1", "== end"),
        source.replace("== 12", "== 21"),
    ] {
        assert!(rejected(&wrong).contains("ensures"), "{wrong}");
    }
}

#[test]
fn tuple_fields_serialize_after_evaluation_and_preserve_unsigned_hints() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn packet(e:Env, row:BytesN<4>)->bool
                reads { persistent[5u32] } modifies { persistent[5u32] }
                ensures { result }
            {
                let p=e.storage().persistent();
                let data=row.to_array();
                let slice=&data[..2];
                p.set::<_,(&str,(&[u8],u32),[u8;4])>(&5u32,&("ab",(slice,17),data));
                let (name,(payload,revision),fixed)=
                    p.get::<_,(String,(Bytes,u32),BytesN<4>)>(&5u32).unwrap();
                name.len()==2 && payload.len()==2 && revision==17 && fixed==row
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("revision==17", "revision==18")).contains("ensures"));
}

#[test]
fn optional_borrows_use_void_only_for_the_absent_payload() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn save(e:Env) -> (bool,bool,u32,u32)
                reads {temporary[1u32],instance[2u32]}
                modifies {temporary[1u32],instance[2u32]}
                ensures { result.0 && result.1 && result.2 == 0 && result.3 == 1 }
            {
                let t=e.storage().temporary();
                let i=e.storage().instance();
                t.remove(&1u32);
                let missing=t.get::<_,Option<Bytes>>(&1u32).is_none();
                t.set::<_,Option<&[u8]>>(&1u32,&None);
                let absent=t.get::<_,Option<Bytes>>(&1u32).unwrap().is_none();
                let mut n = 0u32;
                let data = [1u8,2];
                t.set::<_,Option<&[u8]>>(&1u32,&Some(&data[..{n+=1;0}]));
                i.set::<_,Option<&str>>(&2u32,&Some("é"));
                let value=i.get::<_,Option<String>>(&2u32).unwrap().unwrap();
                let bytes=t.get::<_,Option<Bytes>>(&1u32).unwrap().unwrap();
                (missing,absent,bytes.len(),n)
            }
        }"#;
    model(source);
    for wrong in [
        source.replace("result.0 &&", "!result.0 &&"),
        source.replace("result.1 &&", "!result.1 &&"),
        source.replace("n+=1;0", "n+=1;1"),
        source.replace("n+=1;0", "n+=2;0"),
    ] {
        assert!(rejected(&wrong).contains("ensures"), "{wrong}");
    }
}

#[test]
fn optional_inputs_keep_their_borrow_kind_and_payload() {
    let source = r#"#[contractimpl] impl Test {
        pub fn run(e:Env) {
            let p=e.storage().persistent();
            let data:&[u8]=b"x";
            let title=Some("é");
            let saved=Some(data);
            p.set::<_,Option<&str>>(&11u32,&title);
            p.set::<_,Option<&[u8]>>(&12u32,&saved);
            p.set(&13u32,&saved);
            p.set(&14u32,&title);
            p.set::<_,Option<(&str,u32)>>(&15u32,&Some(("x",7)));
            p.set(&16u32,&(saved,11u32));
            p.set(&(title,0u32),&false);
        }
    }"#;
    compile_unverified(&contract(source)).unwrap();
    for (old, new, why) in [
        ("&11u32,&title", "&11u32,&saved", "Option matching"),
        ("Option<&str>", "Option", "Option"),
        ("&11u32,&title", "&11u32,&u32::default()", "Option matching"),
        ("&12u32,&saved", "&12u32,&title", "Option matching"),
        ("&11u32,&title", "&11u32,&Some(data)", "local str"),
        ("&12u32,&saved", "&12u32,&Some([1u8,2])", "borrowed"),
        ("Option<&[u8]>", "Option<&[u32]>", "must be &str or &[u8]"),
        ("&11u32,&title", "&11u32,&Some(\"x\",\"y\")", "expects 1"),
    ] {
        let message = error(&source.replace(old, new));
        assert!(message.contains(why), "{new}: {message}");
    }
}

#[test]
fn fixed_arrays_in_unborrowed_tuples_round_trip_at_the_declared_width() {
    let source = r#"
        type Row=([u8;4],(u32,[u8;2]));
        #[contractimpl] impl Test {
            pub fn run(e:Env,row:BytesN<4>,key:BytesN<2>)->bool
                reads {persistent[1u32]} modifies {persistent[1u32]}
                ensures { result }
            {
                let p=e.storage().persistent();
                p.set::<_,Row>(&1u32,&(row.to_array(),(7,key.to_array())));
                let saved:Option<Row>=p.get(&1u32);
                let (head,(version,tail))=saved.unwrap();
                let restored=p.update::<_,Row>(&1u32,|old| {
                    let (first,(n,last))=old.unwrap();
                    (first,(n+1,last))
                });
                let (data,(next,marker))=p.get::<_,(BytesN<4>,(u32,BytesN<2>))>(&1u32).unwrap();
                BytesN::from_array(&e,&head)==row && version==7 && BytesN::from_array(&e,&tail)==key
                    && next==8 && data==row && marker==key
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("next==8", "next==9")).contains("ensures"));
    for wrong in [
        source.replace("(7,key.to_array())", "(7,[0u8;3])"),
        source.replace("saved:Option<Row>", "saved:Option<([u32;4],(u32,[u8;2]))>"),
        source.replace("->bool", "->Row"),
    ] {
        assert!(!error(&wrong).is_empty(), "{wrong}");
    }
}

#[test]
fn nested_let_evaluates_once_before_shadowing_and_checks_names_in_order() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn unpack(x:u32)->(u32,u32,u32,u32)
                reads {}
                ensures { result.0==1 && result.1==3 && result.2==x && result.3==1 }
            {
                let mut count=0u32;
                let (x,(mut y,(_,saved)))={ count+=1; (1u32,(2u32,(true,x))) };
                y+=1;
                (x,y,saved,count)
            }
        }"#;
    model(source);
    for wrong in [
        source.replace("count+=1", "count+=2"),
        source.replace("(true,x)", "(true,1u32)"),
    ] {
        assert!(rejected(&wrong).contains("ensures"), "{wrong}");
    }
    for (pat, expected) in [
        ("(a,(a,b))", "duplicate binding a"),
        ("((a,b),b)", "duplicate binding b"),
        ("((a,b),(b,a))", "duplicate binding b"),
        ("((a,a),(b,b))", "duplicate binding a"),
        ("(a,(b,1))", "irrefutable record binding"),
        ("(a,(b,c,d))", "product pattern expects 2 arguments, got 3"),
        ("(a,(b,(c,d)))", "matching product pattern"),
        ("(a,&(b,c))", "expected tuple binding"),
    ] {
        let source = format!(
            "#[contractimpl] impl Test {{pub fn bad(){{let {pat}=((1u32,2u32),(3u32,4u32));}}}}"
        );
        let why = error(&source);
        assert!(why.contains(expected), "{pat}: {why}");
    }
}

#[test]
fn borrowed_storage_types_work_only_in_serializing_positions() {
    for domain in ["persistent", "instance", "temporary"] {
        let source = r#"
            const NAME:&str="Label";
            #[contractimpl] impl Test {
                pub fn run(e:Env) -> (String,Bytes) {
                    let p=e.storage().STORE();
                    let data:&[u8]=b"ab";
                    p.set::<_,&str>(&1u32,&NAME);
                    p.set(&2u32,&data);
                    p.set(&3u32,&"");
                    p.set::<_,&[u8]>(&4u32,&&data[..0]);
                    let saved=("ok",(data,3u32));
                    p.set::<u32,(&str,(&[u8],u32))>(&5,&saved);
                    p.set(&6u32,&saved);
                    let names=["x","abc"];
                    let rows=[data,&data[..1]];
                    p.set(&7u32,&names[0]);
                    p.set::<_,&str>(&8u32,&names[1]);
                    p.set(&9u32,&rows[0]);
                    p.set::<_,&[u8]>(&10u32,&rows[1]);
                    (p.get::<_,String>(&1u32).unwrap(),p.get::<_,Bytes>(&2u32).unwrap())
                }
            }"#
        .replace("STORE", domain);
        compile_unverified(&contract(&source)).unwrap();
    }
    for (call, expected) in [
        ("p.set::<_,&str>(&1u32,&b)", "local str"),
        ("p.set::<_,&[u8]>(&1u32,&title)", "borrowed"),
        ("p.set::<_,&[u8]>(&1u32,&array)", "borrowed"),
        (
            "p.set::<_,&[u8]>(&1u32,&array[0])",
            "storage value expected",
        ),
        ("p.set::<_,&[u8]>(&1u32,&array[..])", "borrowed"),
        ("p.set::<_,&[u32]>(&1u32,&words)", "must be &str or &[u8]"),
        ("p.set(&1u32,&words)", "fixed arrays"),
        ("p.set(&1u32,title)", "shared reference"),
        ("p.set(&1u32,&array[..])", "shared reference"),
        ("p.set::<_,(&str,u32)>(&1u32,&(title,true))", "expected U32"),
        (
            "p.set::<_,(&str,u32)>(&1u32,&wrong)",
            "storage value expected",
        ),
        (
            "p.set::<_,(&str,u32)>(&1u32,&(title,))",
            "storage value tuple expects",
        ),
        ("p.get::<_,&str>(&1u32)", "unsupported"),
        ("p.get::<_,Option<&str>>(&1u32)", "unsupported"),
        ("p.get::<_,Option<&[u8]>>(&1u32)", "unsupported"),
        ("p.get::<_,(&str,u32)>(&1u32)", "unsupported"),
        ("p.update::<_,&[u8]>(&1u32,|_| &array[..])", "unsupported"),
        ("p.update::<_,Option<&[u8]>>(&1u32,|_| None)", "unsupported"),
        (
            "p.try_update::<_,Option<&str>,u32>(&1u32,|_| Ok(Some(title)))",
            "unsupported",
        ),
        (
            "p.try_update::<_,&str,u32>(&1u32,|_| Ok(title))",
            "unsupported",
        ),
        ("e.executable_refs().set(&b,&title)", "expected BytesN"),
    ] {
        let source = format!(
            "#[contractimpl] impl Test {{ pub fn bad(e:Env,b:String) {{
                let p=e.storage().persistent();
                let title:&str=\"Title\"; let wrong=(title,false);
                let array=[1u8,2]; let wide=[1u32]; let words=&wide[..];
                {call};
            }} }}"
        );
        let why = error(&source);
        assert!(why.contains(expected), "{call}: {why}");
    }
    for sig in [
        "pub fn f(e:Env)->Option<&str> { Some(\"Title\") }",
        "pub fn f(e:Env)->([u8;4],u32) { ([0u8;4],5u32) }",
        "pub fn f(e:Env)->&str { \"Title\" }",
        "pub fn f(e:Env)->(&str,u32) { (\"Title\",1u32) }",
        "pub fn f(e:Env,b:&[u8]) { e.storage().instance().set(&1u32,&b); }",
    ] {
        error(&format!("#[contractimpl] impl Test {{ {sig} }}"));
    }
}
