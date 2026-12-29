//! The source and the lifted program must agree on the active constructor,
//! guard visits, argument effects, early exits and skipped payloads.
use crate::{diagnostic, model, proof_error};

#[test]
fn stored_discriminants_win_even_for_void_and_error_payloads() {
    let source = r#"
        #[contract] pub fn status(p:bool, raw:Val)->(bool,bool)
        ensures { result.0==p && result.1==p } {
            let option:Option<Val> = if p {Some(raw)} else {None};
            let reply:Result<Val,Error> = if p {Ok(raw)} else {Err(Error::from_contract_error(7))};
            let some=match option { None=>false, Some(_)=>true };
            let ok=match reply { Ok(_)=>true, Err(_)=>false };
            (some,ok)
        }"#;
    model(source);
    for mutation in [
        source.replace("Some(_)=>true", "Some(_)=>false"),
        source.replace("Err(_)=>false", "Err(_)=>true"),
    ] {
        let cause = proof_error(&mutation);
        assert!(cause.contains("ensures"), "{cause}");
    }
}

#[test]
fn only_selected_suffixes_run_with_one_evaluation_of_the_scrutinee() {
    model(
        r#"
        #[contract] pub fn classify(x:Option<bool>, d:u32)->u32
        traps_if { x==Some(true) && d==0 }
        ensures { x.is_none() || result>0 }
        ensures { x.is_some() || result==0 } {
            let mut visits=0u32;
            let selected=match ({ visits+=1; x }) {
                None => return 0,
                Some(false) => 1u32,
                Some(true) => 1u32/d,
            };
            assert!(visits==1);
            selected+visits
        }"#,
    );
}

#[test]
fn interleaved_groups_guard_retries_and_borrow_updates_stay_in_order() {
    model(
        r#"
        #[contract]pub fn interleaved(x:Option<bool>)->u32
        ensures { result==if x.is_none(){0}else if x.unwrap(){2}else{1} } {
            match x { Some(false)=>1, None=>0, Some(true)=>2 }
        }"#,
    );
    model(
        r#"
        #[contract]pub fn retry()->bool ensures{result} {
            let mut calls=0u32;
            let mut x=Some(3u32);
            let yes=match x {
                Some(0..=4) | Some(2..=6) if { calls+=1; calls>1 } => true,
                _=>false
            };
            match &mut x { Some(v)=>*v+=1, None=>{} }
            calls==2 && yes && x==Some(4u32)
        }"#,
    );
    for (arms, reason) in [
        ("Some(true)=>1,None=>0", "non-exhaustive"),
        ("None=>0,Some(_)=>1,Some(true)=>2", "duplicate match arm"),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn test(x:Option<bool>)->u32{{match x{{{arms}}}}}"
        ));
        assert!(err.contains(reason), "{err}");
    }
}
