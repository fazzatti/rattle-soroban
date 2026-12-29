use crate::{diagnostic, model, proof_error};

#[test]
fn shared_tests_and_consuming_unwrap_are_valid_function_items() {
    let body = r#"
      use core::num::NonZeroU32;
      use core::option::Option as Maybe;
      #[contract]pub fn checked(a:u32,b:u32)->Option<u32>
        ensures{result.is_none()==(a==0||b==0)}
        ensures{result.is_none()||result.unwrap()==a.max(b)}{
        let times=[a,b].map(NonZeroU32::new);
        if times.iter().any(Maybe::is_none){return None;}
        let ready=times.map(Option::<NonZeroU32>::unwrap);
        Some(ready[0].max(ready[1]).get())
      }"#;
    model(body);
    assert!(proof_error(&body.replace("a.max(b)", "a.min(b)")).contains("checked"));
    model(
        r#"
        #[contract]pub fn paths()->bool ensures{result}{
            let fields=[Some(9u32),None,Some(7u32)];
            let filled=fields.map(Option::<_>::unwrap_or_default);
            let available=fields.into_iter().filter(Option::is_some).count();
            Option::is_some(&fields[0]) && Option::is_none(&fields[1]) &&
                Option::unwrap(fields[2])==7 && available==2 && filled[1]==0 &&
                Option::<u32>::is_none(&None) && Option::<_>::unwrap(Some(7u32))==7
        }"#,
    );
}

#[test]
fn result_methods_distinguish_success_and_error_receivers() {
    model(
        r#"
        use core::result::Result as Reply;
        #[contracterror]#[repr(u32)]enum ErrCode{Bad=1}
        #[contract]pub fn replies()->bool ensures{result}{
            let ok:Result<u32,ErrCode>=Ok(4);
            let fail:Result<u32,ErrCode>=Err(ErrCode::Bad);
            let replies=[ok,fail];
            let values=replies.map(Reply::ok);
            let codes=replies.map(Result::err);
            replies.iter().any(Reply::is_err) && replies.iter().any(Result::is_ok) &&
                values[0].unwrap()==4 && values[1].is_none() &&
                codes[0].is_none() && codes[1].unwrap()==ErrCode::Bad &&
                Reply::<u32,ErrCode>::unwrap(ok)==4 && Reply::unwrap_err(fail)==ErrCode::Bad
        }"#,
    );
}

#[test]
fn callback_receivers_preserve_reference_depth_and_type_parameters() {
    for (expr, why) in [
        ("xs.map(Option::is_none)", "shared reference"),
        ("xs.iter().map(Option::unwrap).count()", "owned value"),
        ("xs.iter().any(Result::is_ok)", "expected a Result"),
        ("xs.map(Option::<u64>::unwrap)", "wrong payload type"),
        ("xs.map(Option::<u32,u8>::unwrap)", "Option"),
        ("xs.map(Option::<4>::unwrap)", "expected a type"),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn invalid(){{let xs=[Some(1u32)];let _={expr};}}"
        ));
        assert!(err.contains(why), "{expr}: {err}");
    }
}

#[test]
fn generic_order_keeps_signed_primitive_order_for_local_words() {
    model(
        r#"
      use core::num::{NonZeroI32, Saturating, Wrapping};
      fn middle<T: Ord+Copy,const N:usize>(samples:[T;N])->Option<T>{
          if N.is_multiple_of(2){return None;}
          let mut sorted=samples;
          sorted.sort_unstable();
          Some(sorted[N/2])
      }
      fn original<T>(v:Wrapping<T>)->T{v.0}
      fn payload<T>(v:Saturating<T>)->T{v.0}
      #[contract]pub fn order()->bool ensures{result}{
          let times=[7i32,-1,i32::MIN].map(NonZeroI32::new).map(Option::unwrap);
          let median=middle(times).unwrap();
          let ring=middle([-3i16,2,6,1,1].map(Wrapping)).unwrap();
          let cap=middle([u64::MAX,1,1<<63].map(Saturating)).unwrap();
          median.get()== -1 && original(ring)==1 && payload(cap)==1u64<<63 &&
             !times.iter().is_sorted() && times.into_iter().min_by_key(|v|*v).unwrap().get()==i32::MIN
      }"#,
    );
}

#[test]
fn generic_arithmetic_bounds_apply_the_wrapper_overflow_policy() {
    model(
        r#"
      fn add<T:core::ops::Add<Output=T>>(a:T,b:T)->T{a+b}
      fn negative<T:core::ops::Neg<Output=T>>(x:T)->T{-x}
      fn flip<T:core::ops::Not<Output=T>>(x:T)->T{!x}
      fn merge<T:core::ops::BitOr<Output=T>>(x:T,y:T)->T{x|y}
      #[contract]pub fn ordinary()->bool ensures{result}{
         let a=NonZeroI16::new(-3).unwrap();
         let b=NonZeroI16::new(1).unwrap();
         let w=Wrapping(1u8);
         let s=Saturating(i16::MIN);
         negative(w).0==255 && flip(w).0==254 && negative(s).0==i16::MAX &&
             merge(a,b)==a && negative(a).get()==3 &&
             add(Wrapping(255u8),w).0==0 && add(s,Saturating(-1)).0==i16::MIN
      }"#,
    );
}

#[test]
fn inferred_variants_accept_imported_core_module_paths() {
    model(
        r#"
        use core::{option,result as replies};
        #[contract]pub fn filtered(n:u32)->Option<u32>
          ensures{result.is_some()==(n!=0)}
          ensures{result.is_none() || result.unwrap()==n}
        {
            let opt:Option<u32>=if n==0{option::Option::None}else{option::Option::Some(n)};
            let reply:Result<u32,u32>=match opt {
                Some(amount)=>replies::Result::Ok(amount),
                None=>replies::Result::Err(1),
            };
            reply.ok()
        }"#,
    );
}
