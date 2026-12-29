use crate::{error, model, rejected};

#[test]
fn sdk_insertions_fix_empty_collections_and_evaluate_the_operands_once() {
    let body = r#"#[contractimpl] impl Test {
        pub fn first(e:Env, id:u32, n:i64) -> (u32,i64,u32)
            reads { }
            ensures { result.0 == id && result.1 == n && result.2 == 3 }
        {
            let mut seen = 0u32;
            let mut ids = Vec::new(&e);
            let mut amounts = Map::new(&e);
            ids.push_back({seen += 1; id});
            amounts.set({seen += 1; id}, {seen += 1; n});
            (ids.first_unchecked(), amounts.get(id).unwrap(), seen)
        }
    }"#;
    model(body);
    assert!(rejected(&body.replace("== 3", "== 4")).contains("ensures"));
}

#[test]
fn empty_sdk_macros_and_first_edits_infer_types_in_lexical_scope() {
    model(
        r#"#[contractimpl] impl Test {
        pub fn mixed(e:Env, n:u32) -> (u32,u32,u32,u32) reads { }
            ensures { result.0 == n && result.1 == 1 && result.2 == 3 && result.3 == 2 }
        {
            let mut ids = vec![&e,];
            let before = ids.len();
            ids.push_front(n);
            let mut index = map![&e];
            index.set(n, before);
            let saved = ids.get_unchecked(0);
            let mut ids = Vec::new(&e);
            ids.insert(0, -4i32);
            let mut list = Vec::new(&e);
            list.append(&ids);
            list.extend_from_array([2,3]);
            let mut pair = vec![&e];
            pair.extend_from_slice(&[5i64,7]);
            (saved, index.len(), list.len(), pair.len())
        }
        pub fn extended(e:Env) -> u32 reads { } ensures { result == 2 } {
            let mut list = Vec::new(&e);
            list.extend([2i64, -3]);
            list.len()
        }
    }"#,
    );
}

#[test]
fn unresolved_or_conflicting_sdk_bindings_do_not_fall_back_to_val() {
    for body in [
        "let v = Vec::new(&e); v.len()",
        "let v = map![&e]; v.len()",
        "let mut v = Vec::new(&e); v.push_back(1u32); v.push_back(-1i32); v.len()",
        "let mut v = vec![&e]; v.push_front(1u64); v.push_back(2u32); v.len()",
        "let mut m = Map::new(&e); m.set(1u32,true); m.set(2u32,4i32); m.len()",
        "let mut m = map![&e]; m.set(1u32,3i32); m.set(-2i32,5i32); m.len()",
        "let v = Vec::new(&e); v.push_back(1u32); v.len()",
        "let mut v = Vec::new(&e); v.push_back(1u32,2u32); v.len()",
        "let mut v = Vec::<i32>::new(&e); v.push_back(2u32); v.len()",
        "let mut m = Map::<u32,bool>::new(&e); m.set(-1i64,true); m.len()",
        "let mut v = Vec::new(&e); v.append(3i32); v.len()",
    ] {
        let msg = error(&format!(
            "#[contractimpl] impl Test {{ pub fn bad(e:Env)->u32 {{ {body} }} }}"
        ));
        assert!(!msg.is_empty(), "{body}");
    }
}

#[test]
fn empty_arrays_and_explicit_val_items_can_establish_a_collection() {
    for init in [
        "Vec::from_array(&e,[])",
        "Vec::from_iter(&e,[])",
        "Vec::from_slice(&e,&[])",
    ] {
        let body = r#"#[contractimpl] impl Test {
            pub fn index(e:Env, n:u32, raw:Val)->(u32,u32,u32)
                reads {}
                ensures { result.0==n && result.1==1 && result.2==1 }
            {
                let mut ids = INIT;
                ids.push_back(n);
                let mut table = Map::from_array(&e,[]);
                table.set(n, raw);
                let mut words = Vec::new(&e);
                words.push_back(raw);
                (ids.get_unchecked(0), table.len(), words.len())
            }
        }"#;
        model(&body.replace("INIT", init));
    }
}

#[test]
fn nonempty_macros_keep_their_constructed_types_across_nearby_inference() {
    let body = r#"#[contractimpl] impl Test {
        pub fn snapshot(e:Env, n:u32) -> u32 reads {} ensures { result == n } {
            let initial = vec![&e,n];
            let mut index = Map::new(&e);
            let _ = 1;
            index.set(7u32,initial);
            let _ = index.len();
            index.get(7).unwrap().get_unchecked(0)
        }
    }"#;
    model(body);
    let msg = error(&body.replace(
        "index.set(7u32,initial);",
        "index.set(7u32,initial); index.set(1u32,vec![&e, true]);",
    ));
    assert!(msg.contains("expected"), "{msg}");
}
