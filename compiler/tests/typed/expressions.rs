use crate::{contract, diagnostic, model, proof_error, verify};
use rattle_soroban::{compile, compile_unverified};

#[test]
fn binding_a_tuple_evaluates_it_once_and_exposes_its_components() {
    let source = r#"#[contract] pub fn change(x:u32)->u32
        ensures { result == x + 2 }
    {
        let _ = 9;
        let (mut first,_,last) = (x,0,1);
        first += last;
        first = first + 1;
        first
    }"#;
    let proof = model(source);
    assert!(proof.contains("claim_change_0"));
}

#[test]
fn record_update_preserves_untouched_fields() {
    let source = r#"#[contracttype] struct Point { x:i32, y:i32 }
        #[contract] pub fn step(p: Point)->Point
            ensures { result.y == p.y }
            ensures { result.x == p.x + 1 }
        { Point { x:p.x+1, ..p } }"#;
    assert!(model(source).contains("claim_step"));
}

#[test]
fn a_nested_conjunction_proves_each_equality_in_source_order() {
    let source = r#"#[contract] pub fn split(a:u32,b:u32,c:u32)->(u32,u32,u32)
        ensures { result.0 == a + 1 && (result.1 == b + 2 && result.2 == c + 3) }
    { (a + 1, b + 2, c + 3) }"#;
    let proof = model(source);
    let claims = proof.split("#[total]").skip(1).collect::<Vec<_>>();
    assert_eq!(claims.len(), 3, "{proof}");
    assert!(claims[0].contains("claim_split_0(") && claims[0].contains("v0 + 1"));
    assert!(claims[1].contains("claim_split_0_part_1(") && claims[1].contains("v0 + 2"));
    assert!(claims[2].contains("claim_split_0_part_2(") && claims[2].contains("v0 + 3"));
}

#[test]
fn neither_arm_of_a_postcondition_disjunction_is_an_unconditional_equality() {
    let source = r#"#[contract] pub fn pick(left:bool,a:u32,b:u32)->u32
        ensures { result == a || result == b }
    { if left { a } else { b } }"#;
    let proof = model(source);
    assert!(!proof.contains("claim_pick"), "{proof}");
    assert!(proof.contains("frame_pick"));
}

#[test]
fn matching_a_constructed_union_exposes_the_payload() {
    let source = r#"#[contracttype] enum Shape { Empty, Pair(u32, u32) }
        #[contract] pub fn width(x:u32, y:u32)->u32
            ensures { result == x }
        {
            let shape = Shape::Pair(x,y);
            match shape { Shape::Pair(n,_) => n, Shape::Empty => 0 }
        }"#;
    assert!(model(source).contains("#[total]"));
}

#[test]
fn empty_union_cases_use_their_wire_tag() {
    let s = r#"#[contracttype] enum State { Off, On(bool) }
        #[contract] pub fn initial()->bool ensures { !result } {
            match State::Off { State::Off=>false, State::On(b)=>b }
        }"#;
    assert!(model(s).contains("initial"));
}

#[test]
fn enum_codes_select_the_matching_arm() {
    let s = r#"#[contracttype] enum Kind { Open=0, Closed=2 }
        #[contract] pub fn closed(k:Kind)->bool ensures { result == (k==Kind::Closed) } {
            match k { Kind::Open=>false, Kind::Closed=>true }
        }"#;
    assert!(model(s).contains("frame_closed"));
}

#[test]
fn option_patterns_distinguish_missing_values() {
    let s = r#"#[contract] pub fn price(x:Option<i128>)->i128
        ensures { result == x.unwrap_or(-1) }
        { match x { None=>-1, Some(n)=>n } }"#;
    assert!(model(s).contains("price"));
}

#[test]
fn the_error_arm_can_use_the_actual_error_code() {
    let s = r#"#[contracterror] enum Failure { Late=1, Missing=2 }
        #[contract] pub fn late(x:Result<u32,Failure>)->bool
        ensures { result == (x.is_err() && x.unwrap_err() == Failure::Late) }
        { match x { Ok(_n)=>false, Err(e)=>e==Failure::Late } }"#;
    assert!(model(s).contains("late"));
}

#[test]
fn literal_arms_have_a_last_default() {
    let s = r#"#[contract] pub fn rating(x:u32)->bool
        ensures { result == (x == 3) }
        { match x { 3=>true, _=>false } }"#;
    assert!(model(s).contains("rating"));
}

#[test]
fn a_const_is_expanded_with_its_declared_width() {
    let s = r#"const RATE:i128=10;
        #[contract] pub fn price(x:i128)->i128
        ensures { result == x * RATE }
        { { &x * RATE } }"#;
    assert!(model(s).contains("*ℤ"));
}

#[test]
fn literal_ranges_unroll_without_an_annotation() {
    let s = r#"#[contract] pub fn count()->u32
        ensures { result == 6 }
        { let mut n=0; for i in 1..4 { n+=i; } n }"#;
    assert!(model(s).contains("count"));
}

#[test]
fn a_bounded_while_traps_on_a_fifth_iteration() {
    let s = r#"#[contract] pub fn upto(x:u32)->u32
        traps_if { x > 4 }
        ensures { result == x }
        { let mut n=0; #[bounded(4)] while n<x { n+=1; } n }"#;
    assert!(model(s).contains("upto"));
}

#[test]
fn an_unbounded_while_has_a_native_loop_only_in_explicit_unverified_mode() {
    let s =
        contract("#[contract] pub fn upto(x:u32)->u32 reads {} {let mut n=0; while n<x {n+=1;} n}");
    let bytes = compile_unverified(&s).unwrap().wasm;
    wasmparser::Validator::new().validate_all(&bytes).unwrap();
    let err = compile(&s, true).err().unwrap();
    assert!(err.contains("finite loop bound"), "{err}");
}

#[test]
fn returning_void_early_does_not_execute_later_writes() {
    let s = r#"#[instance] static X:u32;
        #[contract] pub fn reset(skip:bool)
        modifies { X } ensures { X == (if skip {old(X)} else {0}) }
        { if skip {return;} X.set(0); }"#;
    assert!(model(s).contains("reset"));
}

#[test]
fn method_paths_must_be_names() {
    let error = diagnostic(r#"#[contract] pub fn run() { (1)(1); }"#);
    assert!(error.contains("expected a name"), "{error}");
}

#[test]
fn arity_errors_include_the_expected_count() {
    let error = diagnostic(r#"fn add(x:u32,y:u32)->u32{x+y} #[contract] pub fn run() { add(1); }"#);
    assert!(error.contains("add expects 2 arguments"), "{error}");
}

#[test]
fn let_bindings_cannot_shadow_spec_results() {
    let error = diagnostic(r#"#[contract] pub fn run() { let result=3; }"#);
    assert!(error.contains("reserved local result"), "{error}");
}

#[test]
fn binding_a_pair_requires_a_tuple() {
    let error = diagnostic(r#"#[contract] pub fn run() { let (x,y)=1; }"#);
    assert!(error.contains("expected tuple initializer"), "{error}");
}

#[test]
fn literal_patterns_are_not_bindings() {
    let error = diagnostic(r#"#[contract] pub fn run() { let (x,0)=(1,0); }"#);
    assert!(error.contains("expected tuple binding"), "{error}");
}

#[test]
fn union_cases_are_not_let_patterns() {
    let error = diagnostic(r#"#[contract] pub fn run() { let Some(x)=Some(1); }"#);
    assert!(error.contains("named let binding"), "{error}");
}

#[test]
fn let_needs_an_initializer() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x:u32; }"#);
    assert!(error.contains("let initializer"), "{error}");
}

#[test]
fn executable_code_after_return_is_rejected() {
    let error = diagnostic(r#"#[contract] pub fn run() { return; let a=9; }"#);
    assert!(error.contains("after return"), "{error}");
}

#[test]
fn a_nested_function_cannot_be_hidden_in_an_export() {
    let error = diagnostic(r#"#[contract] pub fn run() { fn other(){} }"#);
    assert!(error.contains("nested declarations"), "{error}");
}

#[test]
fn assignment_requires_mutability() {
    let error = diagnostic(r#"#[contract] pub fn run() { let a=1; a+=1; }"#);
    assert!(error.contains("needs let mut"), "{error}");
}

#[test]
fn assignment_requires_a_declaration() {
    let error = diagnostic(r#"#[contract] pub fn run() { a=1; }"#);
    assert!(error.contains("unknown assignment target"), "{error}");
}

#[test]
fn a_cycle_between_constants_is_reported() {
    let error =
        diagnostic(r#"const A:u32=B; const B:u32=A; #[contract] pub fn run() { let n=A; }"#);
    assert!(error.contains("recursive constant A"), "{error}");
}

#[test]
fn constant_initializers_cannot_refer_to_local_variables() {
    let error = diagnostic(r#"const K:u32=x+1; #[contract] pub fn run(x:u32) { let n=K; }"#);
    assert!(error.contains("constants must be literals"), "{error}");
}

#[test]
fn codes_need_a_known_case() {
    let error = diagnostic(
        r#"#[contracttype] enum Choice{Good=0} #[contract] pub fn run() { let n=Choice::Bad; }"#,
    );
    assert!(error.contains("unknown variant Choice::Bad"), "{error}");
}

#[test]
fn unknown_union_constructors_fail() {
    let error = diagnostic(
        r#"#[contracttype] enum Choice{Good} #[contract] pub fn run() { let n=Choice::Bad(); }"#,
    );
    assert!(error.contains("unknown variant Choice::Bad"), "{error}");
}

#[test]
fn unknown_names_are_not_implicit_storage() {
    let error = diagnostic(r#"#[contract] pub fn run() { let a=unknown; }"#);
    assert!(error.contains("unknown value unknown"), "{error}");
}

#[test]
fn record_literal_requires_a_known_record() {
    let error = diagnostic(r#"#[contract] pub fn run() { let a=Missing { x:0 }; }"#);
    assert!(error.contains("unknown struct Missing"), "{error}");
}

#[test]
fn record_paths_must_be_unqualified() {
    let error = diagnostic(r#"#[contract] pub fn run() { let a=X::Y { x:0 }; }"#);
    assert!(error.contains("expected a struct name"), "{error}");
}

#[test]
fn record_literal_rejects_unknown_fields() {
    let error = diagnostic(
        r#"#[contracttype] struct Point{x:u32} #[contract] pub fn run() { let p=Point{z:2}; }"#,
    );
    assert!(error.contains("unknown field z"), "{error}");
}

#[test]
fn record_literal_rejects_duplicate_fields() {
    let error = diagnostic(
        r#"#[contracttype] struct Point{x:u32} #[contract] pub fn run() { let p=Point{x:2,x:3}; }"#,
    );
    assert!(error.contains("duplicate field x"), "{error}");
}

#[test]
fn a_record_base_must_not_repeat_a_call() {
    let error = diagnostic(
        r#"#[contracttype] struct Point{x:u32} fn point()->Point{Point{x:1}} #[contract] pub fn run() { let p=Point{..point()}; }"#,
    );
    assert!(error.contains("bind the struct update base"), "{error}");
}

#[test]
fn unknown_tuple_field_is_reported() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=(1,2).3; }"#);
    assert!(error.contains("unknown field 3"), "{error}");
}

#[test]
fn an_enum_is_not_a_record() {
    let error =
        diagnostic(r#"#[contracttype] enum E{A=0} #[contract] pub fn run() { let n=E::A.x; }"#);
    assert!(error.contains("unknown field x"), "{error}");
}

#[test]
fn primitive_types_have_no_fields() {
    let error = diagnostic(r#"#[contract] pub fn run() { let n=true.x; }"#);
    assert!(error.contains("unknown field x"), "{error}");
}

#[test]
fn matching_after_a_wildcard_is_unreachable() {
    let error = diagnostic(r#"#[contract] pub fn run() { let n=match 1{_=>0,1=>1}; }"#);
    assert!(error.contains("final fallback"), "{error}");
}

#[test]
fn pattern_bindings_are_scoped_and_cannot_repeat() {
    model("#[contract] pub fn run(x:u32)->u32 ensures { result==x } {match x {v=>v}}");
    let error = diagnostic(r#"#[contract] pub fn run() { let n=match (1,2){(x,x)=>0}; }"#);
    assert!(error.contains("pattern binding"), "{error}");
}

#[test]
fn a_union_pattern_requires_a_valid_case() {
    let error = diagnostic(
        r#"#[contracttype] enum E{A} #[contract] pub fn run() { let n=match E::A{E::B=>0}; }"#,
    );
    assert!(error.contains("unknown union case"), "{error}");
}

#[test]
fn patterns_must_match_the_type() {
    let error = diagnostic(r#"#[contract] pub fn run() { let n=match false{None=>0}; }"#);
    assert!(error.contains("does not match the value type"), "{error}");
}

#[test]
fn reference_patterns_cannot_silently_change_the_payload_type() {
    let error =
        diagnostic(r#"#[contract] pub fn run() { let n=match Some(1){Some(&x)=>0,_=>1}; }"#);
    assert!(error.contains("expected a variant binding"), "{error}");
}

#[test]
fn match_arms_cannot_repeat() {
    let error = diagnostic(r#"#[contract] pub fn run() { let n=match 1{0=>0,0=>1,_=>2}; }"#);
    assert!(error.contains("duplicate match arm"), "{error}");
}

#[test]
fn a_single_bool_arm_cannot_cover_both_values() {
    let error = diagnostic(r#"#[contract] pub fn run() { let n=match true{true=>1}; }"#);
    assert!(error.contains("non-exhaustive"), "{error}");
}

#[test]
fn a_struct_requires_a_default_match_arm() {
    let error = diagnostic(
        r#"#[contracttype] struct Point{x:u32} #[contract] pub fn run() { let n:u32=match (Point{x:0}){}; }"#,
    );
    assert!(error.contains("non-exhaustive"), "{error}");
}

#[test]
fn infinite_integer_domains_need_a_default() {
    let error = diagnostic(r#"#[contract] pub fn run() { let n=match 1{0=>0,1=>1}; }"#);
    assert!(error.contains("non-exhaustive"), "{error}");
}

#[test]
fn oversized_explicit_loop_bounds_fail() {
    let error = diagnostic(r#"#[contract] pub fn run() { #[bounded(65)] while true {} }"#);
    assert!(error.contains("cannot exceed 64"), "{error}");
}

#[test]
fn the_loop_bound_must_be_a_literal() {
    let error = diagnostic(r#"#[contract] pub fn run() { #[bounded(n)] while true {} }"#);
    assert!(error.contains("expected #[bounded(N)]"), "{error}");
}

#[test]
fn a_loop_rejects_unsupported_attributes() {
    let error = diagnostic(r#"#[contract] pub fn run() { #[unroll] while true {} }"#);
    assert!(error.contains("only #[bounded(N)]"), "{error}");
}

#[test]
fn open_ended_ranges_cannot_be_unrolled_implicitly() {
    let error = diagnostic("#[contract] pub fn run() { for i in 1.. {} }");
    assert!(error.contains("range with a start and end"), "{error}");
}

#[test]
fn arbitrary_iterators_are_rejected() {
    let error = diagnostic("#[contract] pub fn run(n:u32) { for i in n {} }");
    assert!(error.contains("iteration requires"), "{error}");
}

#[test]
fn nested_loop_expansion_has_a_limit() {
    let error = diagnostic(r#"#[contract] pub fn run() { for i in 0..64 { for j in 0..64 {} } }"#);
    assert!(error.contains("too many instructions"), "{error}");
}

#[test]
fn only_supported_suffixes_can_set_literal_widths() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=42float; }"#);
    assert!(error.contains("unknown integer suffix"), "{error}");
}

#[test]
fn floating_point_literals_are_rejected() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=1.2; }"#);
    assert!(error.contains("unsupported literal"), "{error}");
}

#[test]
fn references_cannot_be_dereferenced() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=*1; }"#);
    assert!(error.contains("unsupported unary operator"), "{error}");
}

#[test]
fn rust_closures_are_not_soroban_values() {
    model(r#"#[contract] pub fn run(x:u32)->u32 ensures { result == x } { let id=|a|a; id(x) }"#);
    let error = diagnostic(r#"#[contract] pub fn run() -> Val { let f=|a:u32|a; f.into_val() }"#);
    assert!(error.contains("unsupported SDK method into_val"), "{error}");
}

#[test]
fn type_mismatch_is_reported_before_emission() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x:bool = 3; }"#);
    assert!(error.contains("expected Bool, got U32"), "{error}");
}

#[test]
fn boolean_addition_is_not_integer_arithmetic() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=true+true; }"#);
    assert!(error.contains("invalid operation +"), "{error}");
}

#[test]
fn a_scalar_cannot_be_cast_to_a_boolean() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=1u32 as bool; }"#);
    assert!(error.contains("invalid conversion"), "{error}");
}

#[test]
fn literals_respect_the_declared_signed_width() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=2147483648i32; }"#);
    assert!(error.contains("outside the range of I32"), "{error}");
}

#[test]
fn literals_respect_the_declared_unsigned_width() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=4294967296u32; }"#);
    assert!(error.contains("outside the range of U32"), "{error}");
}

#[test]
fn an_unknown_method_gives_the_receiver_type() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=1.travel(); }"#);
    assert!(error.contains("unknown method travel on U32"), "{error}");
}

#[test]
fn reserved_callbacks_cannot_be_called_internally() {
    let error = diagnostic(
        r#"#[contract] pub fn __constructor(){} #[contract] pub fn run() { __constructor(); }"#,
    );
    assert!(error.contains("cannot call reserved entry"), "{error}");
}

#[test]
fn a_storage_reference_is_not_a_variable() {
    let error = diagnostic(r#"#[instance] static X:u32; #[contract] pub fn run() { let n=X; }"#);
    assert!(error.contains("unknown value X"), "{error}");
}

#[test]
fn a_contract_has_no_implicit_imports() {
    let error = diagnostic(r#"#[contract] pub fn run() { register(); }"#);
    assert!(error.contains("unknown function register"), "{error}");
}

#[test]
fn token_clients_require_an_existing_method() {
    let error = diagnostic(r#"#[contract] pub fn run() { token::borrow(); }"#);
    assert!(error.contains("unknown token function borrow"), "{error}");
}

#[test]
fn raw_host_arguments_are_type_checked() {
    let error = diagnostic(r#"#[contract] pub fn run() { host::vec_len(0); }"#);
    assert!(error.contains("expected VecObject"), "{error}");
}

#[test]
fn storage_methods_are_checked_per_durability() {
    let error = diagnostic(
        r#"#[instance] static Items:u32; #[contract] pub fn run() { Items.extend_ttl(100,500); }"#,
    );
    assert!(error.contains("invalid storage operation"), "{error}");
}

#[test]
fn error_values_need_a_declared_discriminant() {
    let error = diagnostic(r#"#[contract] pub fn run() { ensure!(false,Unknown::Oops); }"#);
    assert!(error.contains("expected a contract error code"), "{error}");
}

#[test]
fn bytes_are_range_checked() {
    let error = diagnostic(r#"#[contract] pub fn run() { let b=bytes![256]; }"#);
    assert!(error.contains("byte must be in 0..=255"), "{error}");
}

#[test]
fn invalid_symbols_fail_at_the_source() {
    let error = diagnostic(r#"#[contract] pub fn run() { let s=symbol!("invalid key"); }"#);
    assert!(error.contains("invalid Symbol"), "{error}");
}

#[test]
fn macros_are_a_closed_set() {
    let error = diagnostic(r#"#[contract] pub fn run() { free!(); }"#);
    assert!(error.contains("unknown macro"), "{error}");
}

#[test]
fn namespaced_macros_are_unsupported() {
    let error = diagnostic(r#"#[contract] pub fn run() { unsafe_host::free!(); }"#);
    assert!(error.contains("unknown macro"), "{error}");
}

#[test]
fn anonymous_val_casts_need_a_result_type() {
    let error =
        diagnostic(r#"#[contract] pub fn run() { let top=2 as Val; let x=top.as_type(); }"#);
    assert!(error.contains("provide a type annotation"), "{error}");
}

#[test]
fn returning_some_uses_the_declared_numeric_type() {
    let s = r#"#[contract] pub fn answer()->Option<u64>
        ensures { result.is_some() && result.unwrap()==42 }
        { Some(42) }"#;
    assert!(model(s).contains("answer"));
}

#[test]
fn result_failure_rolls_back_while_success_returns_the_amount() {
    let s = r#"#[contracterror] enum Denied{Negative=7}
        #[contract] pub fn price(x:i128)->Result<i128,Denied>
        traps_if { x < 0 }
        ensures { result.is_ok() && result.unwrap()==x }
        { if x<0 { Err(Denied::Negative) } else { Ok(x) } }"#;
    assert!(model(s).contains("price"));
}

#[test]
fn an_annotated_typed_contract_requests_checks_even_without_a_flag() {
    let s = contract("#[contract] pub fn get()->u64 reads {} { 1 }");
    let m = compile(&s, false).unwrap();
    assert!(m.checks.is_some());
}

#[test]
fn the_library_can_inspect_an_unannotated_module() {
    let s = contract("#[contract] pub fn get()->u64 { 1 }");
    let m = compile(&s, false).unwrap();
    assert!(m.checks.is_none());
}

#[test]
fn a_typed_client_can_recover_from_a_remote_error() {
    let s = r#"#[contractclient] trait Oracle {fn read()->u64;}
        #[contract] pub fn get(addr:Address)->u64
        calls { Oracle::try_read(addr) }
        ensures { result == response(0).unwrap_or(1) }
        { Oracle::try_read(addr).unwrap_or(1) }"#;
    assert!(model(s).contains("get"));
}

#[test]
fn dynamic_invocation_preserves_the_success_flag() {
    let s = r#"#[contract] pub fn status(addr:Address,m:Symbol,args:Vec<Val>)->bool
        calls { env::try_invoke_contract(addr,m,args) }
        ensures { result == response(0).is_ok() }
        { env::try_invoke_contract(addr,m,args).is_ok() }"#;
    assert!(model(s).contains("status"));
}

#[test]
fn an_untyped_rust_path_cannot_be_an_sdk_value() {
    let error = diagnostic(r#"#[contract] pub fn run() { let v=unknown::ty; }"#);
    assert!(error.contains("unknown value"), "{error}");
}

#[test]
fn qualified_generic_invocations_are_disallowed() {
    let error = diagnostic(r#"#[contract] pub fn run() { let a=foo::<u32>(); }"#);
    assert!(error.contains("expected a name"), "{error}");
}

#[test]
fn host_intrinsics_reject_an_invalid_numeric_argument() {
    let error = diagnostic(r#"#[contract] pub fn run() { let b=prng::random_bytes(false); }"#);
    assert!(error.contains("expected U32"), "{error}");
}

#[test]
fn invalid_contract_error_case_uses_the_original_spelling() {
    let error = diagnostic(
        r#"#[contracterror] enum Bad{Oops=1} #[contract] pub fn run() { ensure!(true,Bad::Missing); }"#,
    );
    assert!(error.contains("Bad::Missing"), "{error}");
}

#[test]
fn an_ordinary_enum_cannot_supply_an_error() {
    let error = diagnostic(
        r#"#[contracttype] enum E{A=1} #[contract] pub fn run() { ensure!(true,E::A); }"#,
    );
    assert!(error.contains("expected a contract error code"), "{error}");
}

#[test]
fn an_unnamed_error_is_not_a_contract_code() {
    let error = diagnostic(r#"#[contract] pub fn run() { ensure!(true,missing); }"#);
    assert!(error.contains("expected a contract error code"), "{error}");
}

#[test]
fn malformed_macro_arguments_are_rejected() {
    let error = diagnostic(r#"#[contract] pub fn run() { assert!(true false); }"#);
    assert!(error.contains("expected"), "{error}");
}

#[test]
fn numeric_constructors_have_typed_inputs() {
    let error = diagnostic(r#"#[contract] pub fn run() { let n=I256::from_i128(true); }"#);
    assert!(error.contains("expected I128"), "{error}");
}

#[test]
fn numeric_constructors_reject_symbols() {
    let error = diagnostic(r#"#[contract] pub fn run(s:Symbol) { let n=u32::from(s); }"#);
    assert!(error.contains("unknown function u32::from"), "{error}");
}

#[test]
fn numeric_types_do_not_expose_arbitrary_statics() {
    let error = diagnostic(r#"#[contract] pub fn run() { let n=u32::foo(); }"#);
    assert!(error.contains("unknown function u32::foo"), "{error}");
}

#[test]
fn optional_accessors_need_the_declared_method() {
    let error = diagnostic(r#"#[contract] pub fn run() { let x=Some(1).missing(); }"#);
    assert!(error.contains("unknown method missing"), "{error}");
}

#[test]
fn the_tuple_pattern_cannot_shadow_the_result() {
    let error = diagnostic(r#"#[contract] pub fn run() { let (value,result)=(1,2); }"#);
    assert!(error.contains("reserved local result"), "{error}");
}

#[test]
fn too_large_for_signed_256_is_a_parse_diagnostic() {
    let error = diagnostic(
        r#"#[contract] pub fn run() { let n=999999999999999999999999999999999999999999999999999999999999999999999999999999999i256; }"#,
    );
    assert!(error.contains("outside the range of I256"), "{error}");
}

#[test]
fn too_large_for_unsigned_256_is_a_parse_diagnostic() {
    let error = diagnostic(
        r#"#[contract] pub fn run() { let n=999999999999999999999999999999999999999999999999999999999999999999999999999999999u256; }"#,
    );
    assert!(error.contains("outside the range of U256"), "{error}");
}

#[test]
fn empty_maps_take_their_types_from_the_result() {
    let s = r#"#[contract] pub fn empty() -> Map<Address, i128>
        ensures { result.len() == 0 }
        { map![] }"#;
    assert!(model(s).contains("empty"));
}

#[test]
fn unannotated_maps_infer_the_key_and_value_from_the_first_entry() {
    let s = r#"#[contract] pub fn reserve(a:Address,b:Address) -> i128
        ensures { result == 15 }
        { let x = map![(a, 10i128), (b, 15)]; x[b] }"#;
    assert!(model(s).contains("reserve"));
}

#[test]
fn an_empty_map_without_context_defaults_to_host_values() {
    let s = r#"#[contract] pub fn empty()->u32 ensures { result == 0 } { let data = map![]; data.len() }"#;
    assert!(model(s).contains("empty"));
}

#[test]
fn a_malformed_map_entry_gets_a_specific_diagnostic() {
    let s = "#[contract] pub fn invalid()->Map<u32,u32>{ map![3] }";
    assert!(diagnostic(s).contains("map! expects (key, value) entries"));
}

#[test]
fn a_map_entry_always_has_two_elements() {
    let s = "#[contract] pub fn invalid()->Map<u32,u32>{ map![(1,2,3)] }";
    assert!(diagnostic(s).contains("map! entry expects 2 arguments"));
}

#[test]
fn map_entries_cannot_change_the_inferred_value_type() {
    let s = "#[contract] pub fn bad(){ let _ = map![(1, true), (2, 3)]; }";
    assert!(diagnostic(s).contains("expected Bool"));
}

#[test]
fn the_val_conversion_can_be_unboxed_by_a_type_annotation() {
    let s = r#"#[contract] pub fn amount(v:i128)->i128
        ensures { result == v }
        { let stored = v.into_val(); stored.as_type() }"#;
    assert!(model(s).contains("amount"));
}

#[test]
fn a_signed_payment_can_commit_to_the_canonical_payload() {
    let s = r#"#[contract] pub fn payload(a:Address, amount:i128) -> BytesN<32>
        ensures { result == crypto::keccak256((a, amount).to_xdr()) }
        { crypto::keccak256((a, amount).to_xdr()) }"#;
    assert!(model(s).contains("payload"));
}

#[test]
fn the_shuffle_preserves_the_input_element_type() {
    let s = r#"#[contract] pub fn change(users:Vec<Address>)->Vec<i128>
        { prng::shuffle(users) }"#;
    assert!(diagnostic(s).contains("expected Vec(I128), got Vec(Address)"));
}

#[test]
fn a_tuple_has_a_stable_layout_and_cannot_be_shuffled() {
    let s = r#"#[contract] pub fn change(pair:(u32,u32))->Vec<u32>
        { prng::shuffle(pair) }"#;
    assert!(diagnostic(s).contains("shuffle requires a vector"));
}

#[test]
fn shift_counts_are_u32_even_for_wide_operands() {
    let s = r#"#[contract] pub fn adjust(n:U256, by:u32)->U256
        ensures { result == n << by }
        { n << by }"#;
    assert!(model(s).contains("adjust"));
}

#[test]
fn a_dynamically_bounded_loop_can_contain_a_statically_bounded_loop() {
    let s = r#"#[contract] pub fn sum(n:u32)->u32
        traps_if { n > 3 }
        ensures { result == n * 2 }
        {
            let mut x=0;
            #[bounded(3)] for i in 0..n {
                for j in 0..2 { x+=1; }
            }
            x
        }"#;
    assert!(model(s).contains("sum"));
}

#[test]
fn a_scalar_is_not_a_collection_iterator() {
    let s = "#[contract] pub fn go(n:u32) { for v in n.iter() {} }";
    assert!(diagnostic(s).contains("iteration requires a vector, map or bytes"));
}

#[test]
fn tuple_bindings_must_be_unique() {
    let s = "#[contract] pub fn go() { let (x,x) = (1,2); }";
    assert!(diagnostic(s).contains("duplicate binding x"));
}

#[test]
fn a_vector_iteration_evaluates_its_source_once() {
    let s = r#"#[instance] static Hits:u32;
        fn collect()->Vec<u32> { Hits.set(Hits.get_or(0)+1); vec![1,2,3] }
        #[contract] pub fn count()->u32
            modifies { Hits }
            ensures { Hits==old(Hits)+1 }
            ensures { result==6 }
        {
            let mut n=0;
            #[bounded(3)] for value in collect().iter() { n+=value; }
            n
        }"#;
    assert!(model(s).contains("claim_count"));
}

#[test]
fn a_bare_none_needs_an_option_type() {
    assert!(diagnostic("#[contract] pub fn go(){ let x = None; }").contains("None"));
}

#[test]
fn a_reserved_response_name_cannot_shadow_the_proof_operator() {
    assert!(diagnostic("#[contract] pub fn response() {}").contains("reserved declaration"));
}

#[test]
fn a_panic_has_the_declared_contract_error() {
    let s = r#"#[contracterror] enum Wrong { Input=7 }
        #[contract] pub fn run(fail:bool)->Symbol
            traps_if { fail }
            ensures { result == symbol_short!("ok") }
            { if fail { panic_with_error!(Wrong::Input); } symbol_short!("ok") }"#;
    assert!(model(s).contains("run"));
}

#[test]
fn a_fixed_buffer_can_be_consumed_as_bytes() {
    let s = "#[contract] pub fn convert(v:BytesN<16>)->Bytes ensures { result.len()==16 } { v.into_bytes() }";
    assert!(model(s).contains("convert"));
}

#[test]
fn checked_quote_propagates_errors_across_different_success_types() {
    let compiled = compile(include_str!("../fixtures/fallible.rt"), true).unwrap();
    verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None).unwrap();
}

#[test]
fn an_option_cannot_return_early_from_a_result_method() {
    let error =
        diagnostic(r#"#[contract] pub fn p(x: Option<u32>) -> Result<u32, Error> { Ok(x?) }"#);
    assert!(error.contains("? needs an Option return"), "{error}");
}

#[test]
fn a_result_must_preserve_the_error_type_on_early_return() {
    let error = diagnostic(
        r#"#[contracterror] enum A { Closed = 1 }
        #[contracterror] enum B { Lost = 1 }
        #[contract] pub fn p(x: Result<u32,A>) -> Result<u32,B> { Ok(x?) }"#,
    );
    assert!(error.contains("same error type"), "{error}");
}

#[test]
fn ok_or_rejects_an_untyped_number_as_a_contract_error() {
    let error = diagnostic("#[contract] pub fn p(x: Option<u32>)->Result<u32,i32> { x.ok_or(1); }");
    assert!(error.contains("contract error type"), "{error}");
}

#[test]
fn a_returned_contract_error_never_commits_a_write() {
    let error = proof_error(
        r#"#[contracterror] enum Fault { Stop = 6 }
        #[instance] static Code: u32;
        #[contract] pub fn cancel() -> Result<u32, Fault>
        modifies { Code } { Code.set(2); Err(Fault::Stop) }"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_disguised_error_is_not_a_successful_public_val() {
    let error = proof_error(
        r#"#[contracterror] enum Fault { Stop = 6 }
        #[contract] pub fn cancel() -> Val reads {} { Fault::Stop.to_val() }"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn question_mark_in_a_specification_cannot_exit_the_method() {
    let error = diagnostic(
        "#[contract] pub fn pass(x: Option<u32>) -> Option<u32> ensures { x? > 0 } { x }",
    );
    assert!(error.contains("unsupported expression"), "{error}");
}

#[test]
fn if_let_keeps_the_outer_name_in_the_else_branch() {
    crate::model(
        r#"#[contract] pub fn score(previous: Option<u32>, x:u32) -> u32
        ensures { result == previous.unwrap_or(x) }
        { if let Some(x) = previous { x } else { x } }"#,
    );
}

#[test]
fn an_if_let_binding_is_limited_to_its_then_block() {
    let err = crate::diagnostic(
        r#"#[contract] pub fn score(previous: Option<u32>) -> u32
        reads {} { if let Some(value) = previous { value } else { value } }"#,
    );
    assert!(err.contains("value"), "{err}");
}

#[test]
fn if_let_runs_an_effectful_expression_once() {
    crate::model(
        r#"#[contract] pub fn score(asset:Address) -> u32
        calls { token::balance(asset,asset) }
        ensures { result == (if response(0)>0 { 7 } else { 0 }) }
        {
            let mut score=0u32;
            if let Some(n) = read(asset) { score=n; }
            score
        }
        fn read(asset:Address)->Option<u32> {if token::balance(asset,asset)>0 { Some(7u32) } else { None }}"#,
    );
}
