use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::compile_unverified;

#[test]
fn replacing_a_key_preserves_cardinality() {
    let s = r#"#[contract] pub fn replace(k:Address,amount:i128)->Map<Address,i128>
        ensures { result.len()==1 }
        ensures { result.contains_key(k) }
        ensures { result[k]==amount }
        { let map:Map<Address,i128>=Map::new(); map.set(k,1).set(k,amount) }"#;
    assert!(model(s).contains("replace"));
}

#[test]
fn removing_a_mapping_leaves_other_keys_untouched() {
    let s = r#"#[contract] pub fn release(k:u32,q:u32)->Map<u32,u32>
        ensures { !result.has(k) && result.has(q) && result[q]==9 }
        { ensure!(k!=q); let m:Map<u32,u32>=Map::new(); m.set(q,9).set(k,2).remove(k) }"#;
    assert!(model(s).contains("release"));
}

#[test]
fn map_lookup_returns_none_instead_of_trapping() {
    let s = r#"#[contract] pub fn absent(k:Symbol)->Option<u64>
        ensures { result.is_none() }
        { let map:Map<Symbol,u64>=Map::new(); map.get(k) }"#;
    assert!(model(s).contains("absent"));
}

#[test]
fn keys_and_values_align_with_the_map_size() {
    let s = r#"#[contract] pub fn export(m:Map<Address,Symbol>)->(Vec<Address>,Vec<Symbol>)
        ensures { result.0.len()==m.len() && result.1.len()==m.len() }
        { (m.keys(),m.values()) }"#;
    assert!(model(s).contains("export"));
}

#[test]
fn typed_vector_literals_preserve_order() {
    let s = r#"#[contract] pub fn pair(x:u64,y:u64)->Vec<u64>
        ensures { result.len()==2 }
        ensures { result[0]==x && result[1]==y }
        { vec![x,y] }"#;
    assert!(model(s).contains("pair"));
}

#[test]
fn optional_front_and_back_distinguish_empty_sequences() {
    let s = r#"#[contract] pub fn empty()->bool
        ensures { result }
        { let v:Vec<u32>=Vec::new(); v.is_empty() && v.front().is_none() && v.back().is_none() }"#;
    assert!(model(s).contains("empty"));
}

#[test]
fn pushing_on_both_ends_then_popping_restores_the_element() {
    let s = r#"#[contract] pub fn middle(x:u32)->u32
        ensures { result==x }
        { vec![x].push_front(0).push_back(1).pop_front().pop_back().front_unchecked() }"#;
    assert!(model(s).contains("middle"));
}

#[test]
fn removing_after_inserting_shifts_the_original_index() {
    let s = r#"#[contract] pub fn shift(x:u32)->u32
        ensures { result==x }
        { vec![1,3].insert(1,x).remove(2).back_unchecked() }"#;
    assert!(model(s).contains("shift"));
}

#[test]
fn appending_and_slicing_use_exclusive_endpoints() {
    let s = r#"#[contract] pub fn join(x:u32)->u32
        ensures { result==x }
        { vec![1].append(vec![2,x]).slice(1,3)[1] }"#;
    assert!(model(s).contains("join"));
}

#[test]
fn optional_access_exposes_the_updated_value() {
    let s = r#"#[contract] pub fn update(x:u32)->u32
        ensures { result==x }
        { vec![0].set(0,x).get(0).unwrap() }"#;
    assert!(model(s).contains("update"));
}

#[test]
fn a_missing_vector_index_does_not_invalidate_the_path() {
    let s = r#"#[contract] pub fn outside(v:Vec<u64>)->u64
        requires { true }
        ensures { result==21 }
        { v.get(v.len()).unwrap_or(21) }"#;
    assert!(model(s).contains("outside"));
}

#[test]
fn a_write_beyond_the_end_is_a_counterexample_to_totality() {
    let s = r#"#[contract] pub fn bad(v:Vec<u64>,i:u32)->Vec<u64>
        requires { true } ensures { result.len()==v.len() }
        { v.set(i,0) }"#;
    assert!(proof_error(s).contains("a local guard"));
}

#[test]
fn a_new_element_is_accessible_at_the_previous_length() {
    let s = r#"#[contract] pub fn extend(v:Vec<u64>,x:u64)->Vec<u64>
        ensures { result.len()==v.len()+1 }
        ensures { result[v.len()]==x }
        { v.push_back(x) }"#;
    assert!(model(s).contains("extend"));
}

#[test]
fn the_index_methods_expose_optional_positions_and_a_presence_bit() {
    let s = r#"#[contract] pub fn indices(xs:Vec<Symbol>,key:Symbol)->(Option<u32>,Option<u32>,bool)
        reads {} { (xs.first_index_of(key),xs.last_index_of(key),xs.contains(key)) }"#;
    assert!(model(s).contains("indices"));
}

#[test]
fn a_byte_sequence_can_be_built_and_spliced() {
    let s = r#"#[contract] pub fn splice()->Bytes
        ensures { result.len()==2 && result[0]==7 && result[1]==3 }
        { Bytes::new().push_back(7).push_back(2).insert(1,9).set(1,3).pop_back() }"#;
    assert!(model(s).contains("splice"));
}

#[test]
fn a_fixed_byte_array_keeps_its_size_across_edits() {
    let s = r#"#[contract] pub fn bytes_at(n:u32)->BytesN<3>
        traps_if { n>255 }
        ensures { result.len()==3 && result[0]==65 && result[1]==n }
        { b"ABC".set(1,n) }"#;
    assert!(model(s).contains("bytes_at"));
}

#[test]
fn byte_literals_and_ranges_use_zero_based_indices() {
    let s = r#"#[contract] pub fn edge()->(u32,u32)
        ensures { result.0==2 && result.1==4 }
        { let b=bytes![1,2,3,4].remove(2).slice(1,3); (b.front_unchecked(),b.back_unchecked()) }"#;
    assert!(model(s).contains("edge"));
}

#[test]
fn empty_bytes_get_returns_none() {
    let s = r#"#[contract] pub fn empty()->bool ensures { result }
        { let b=Bytes::new(); b.front().is_none() && b.back().is_none() && b.get(0).is_none() }"#;
    assert!(model(s).contains("empty"));
}

#[test]
fn fixed_width_conversions_guard_the_length() {
    let s = r#"#[contract] pub fn digest(x:Bytes)->BytesN<32>
        traps_if {x.len()!=32}
        ensures { result.len()==32 }
        { x as BytesN<32> }"#;
    assert!(model(s).contains("digest"));
}

#[test]
fn string_and_symbol_lengths_count_bytes() {
    let s = r#"#[contract] pub fn size()->(u32,u32)
        ensures { result.0==4 && result.1==3 }
        { (String::from_str("🌎").len(),Symbol::new("USD").len()) }"#;
    assert!(model(s).contains("size"));
}

#[test]
fn wrapping_a_val_preserves_its_payload() {
    let s = r#"#[contract] pub fn round_trip(n:i128)->i128
        ensures { result==n }
        { let v=n as Val; v.as_type() }"#;
    assert!(model(s).contains("round_trip"));
}

#[test]
fn mixed_address_and_string_conversions_have_standard_abi_types() {
    let s = r#"#[contract] pub fn format(a:Address, b:MuxedAddress)->(Address,MuxedAddress,String,Val)
        { let name=a.to_string();
          let bytes=name.to_bytes();
          (Address::from_string(bytes.to_string()), MuxedAddress::from_string(b.to_strkey()),
           String::from_bytes(bytes), a.executable()) }"#;
    let m = compile_unverified(&contract(s)).unwrap();
    wasmparser::Validator::new().validate_all(&m.wasm).unwrap();
}

#[test]
fn reading_an_input_mapping_obeys_its_presence_flag() {
    let s = r#"#[contract] pub fn find(m:Map<u32,u32>,i:u32)->Option<u32>
        ensures { result.is_some()==m.has(i) } { m.get(i) }"#;
    assert!(model(s).contains("find"));
}

#[test]
fn a_symbolic_index_in_a_byte_literal_is_still_bounded() {
    let s = r#"#[contract] pub fn read(i:u32)->u32
        traps_if { i>=3 } ensures { result<=255 }
        { bytes![1,2,3][i] }"#;
    assert!(model(s).contains("read"));
}

#[test]
fn the_left_half_of_an_append_is_unchanged() {
    let s = r#"#[contract] pub fn start(n:u32)->u32
        ensures { result==n } { vec![n].append(vec![1])[0] }"#;
    assert!(model(s).contains("start"));
}

#[test]
fn a_dynamic_append_preserves_bounds() {
    let s = r#"#[contract] pub fn read(v:Vec<u32>,i:u32)->u32
        traps_if { i>v.len() }
        { v.append(vec![5])[i] }"#;
    assert!(model(s).contains("read"));
}

#[test]
fn empty_literal_access_is_optional() {
    let s = r#"#[contract] pub fn head()->Option<u32>
        ensures { result.is_none() }
        { let xs:Vec<u32>=vec![]; xs.front() }"#;
    assert!(model(s).contains("head"));
}

#[test]
fn a_dynamic_val_collection_can_be_read_as_a_typed_element() {
    let s = r#"#[contract] pub fn item(x:u32)->u32 reads {}
        { let xs:Vec<Val>=vec![x]; host::vec_get(xs,0) }"#;
    assert!(model(s).contains("item"));
}

#[test]
fn a_nontrivial_expression_can_supply_the_indexed_value_in_a_specification() {
    let s = r#"#[contract] pub fn pick(t:(Vec<u32>,bool))->u32
        ensures { result==t.0[0] } { t.0[0] }"#;
    assert!(model(s).contains("pick"));
}

#[test]
fn a_verified_map_delete_needs_a_present_key() {
    let error = proof_error(
        r#"#[contract] pub fn clear(m:Map<Address,u32>, k:Address)->Map<Address,u32>
        requires { true } ensures { !result.has(k) } {m.remove(k)}"#,
    );
    assert!(error.contains("under the stated preconditions"), "{error}");
}

#[test]
fn measuring_the_tail_does_not_hide_a_trap_on_an_empty_sequence() {
    let error = proof_error(
        r#"#[contract] pub fn tail(xs:Vec<u32>)->u32
        requires { true } ensures { result + 1 == xs.len() } {xs.pop_back().len()}"#,
    );
    assert!(error.contains("under the stated preconditions"), "{error}");
}

#[test]
fn the_guard_on_a_bounded_loop_does_not_make_a_later_call_conditional() {
    let s = r#"#[contract] pub fn debit(xs:Vec<u32>,token:Address,owner:Address)->i128
        calls { token::balance(token,owner) }
        ensures { result == response(0) }
        { #[bounded(4)] for i in 0..xs.len() { ensure!(xs[i]>0); }
          token::balance(token,owner) }"#;
    assert!(model(s).contains("debit"));
}

#[test]
fn map_positions_select_distinct_keys_and_their_own_words() {
    let s = r#"#[contract] pub fn lookup(m:Map<Address,i128>,i:u32,j:u32)->i128
        ensures { result==m[host::map_key_by_pos(m,i)] }
        { ensure!(i!=j);
          let first=host::map_key_by_pos(m,i);
          let second=host::map_key_by_pos(m,j);
          ensure!(first!=second);
          let left=host::map_val_by_pos(m,i);
          let right=host::map_val_by_pos(m,j);
          ensure!(right>0);
          left }"#;
    assert!(model(s).contains("lookup"));
    let wrong_key = s.replace("m,i)]", "m,j)]");
    assert!(proof_error(&wrong_key).contains("ensures"));
    let wrong_value = s.replace("left }", "right }");
    assert!(proof_error(&wrong_value).contains("ensures"));
}

#[test]
fn the_same_decoded_key_cannot_occupy_two_distinct_map_positions() {
    let s = r#"#[contract] pub fn equal(m:Map<u32,u32>,i:u32,j:u32)->bool
        ensures { result == (i==j) }
        { host::map_key_by_pos(m,i)==host::map_key_by_pos(m,j) }"#;
    assert!(model(s).contains("equal"));
    assert!(proof_error(&s.replace("i==j", "i!=j")).contains("ensures"));
}

#[test]
fn a_successful_map_key_does_not_guarantee_a_successful_value_decode() {
    let s = r#"#[contract] pub fn check(m:Map<Symbol,u32>)->Symbol
        requires { m.len()>0 }
        { host::map_key_by_pos(m,0) }"#;
    assert!(proof_error(s).contains("under the stated preconditions"));
    let partial = s.replace("requires { m.len()>0 }", "ensures { m.has(result) }");
    assert!(model(&partial).contains("check"));
    let unguarded = partial.replace("m.has(result)", "m[result]==host::map_val_by_pos(m,0)");
    assert!(proof_error(&unguarded).contains("undefined specification expression"));
}

#[test]
fn a_dynamic_map_value_can_be_read_by_position() {
    let s = r#"#[contract] pub fn first(m:Map<Address,Val>)->u32
        traps_if { m.len() == 0 }
        { host::map_val_by_pos(m,0) }"#;
    assert!(model(s).contains("first"));
}

#[test]
fn an_in_bounds_map_entry_still_needs_the_requested_value_type() {
    let error = proof_error(
        r#"#[contract] pub fn first(m:Map<Address,Val>)->u32
        requires { m.len() > 0 }
        { host::map_val_by_pos(m,0) }"#,
    );
    assert!(error.contains("under the stated preconditions"), "{error}");
}

#[test]
fn a_dynamic_value_cannot_be_promised_to_always_have_a_numeric_tag() {
    let error = proof_error(
        r#"#[contract] pub fn decode(v:Val)->u32
        requires { true } { v.as_type() }"#,
    );
    assert!(error.contains("under the stated preconditions"), "{error}");
}

#[test]
fn boxing_a_number_does_not_turn_it_into_a_symbol() {
    let error = proof_error(
        r#"#[contract] pub fn bogus(n:u32)->Symbol
        reads {} { n.to_val().as_type() }"#,
    );
    assert!(error.contains("No successful execution"), "{error}");
}

#[test]
fn a_raw_vector_lookup_cannot_reinterpret_a_typed_element() {
    let error = diagnostic(
        r#"#[contract] pub fn bad(xs:Vec<Symbol>)->u32
        reads {} { host::vec_get(xs, 0) }"#,
    );
    assert!(error.contains("expected U32, got Symbol"), "{error}");
}

#[test]
fn an_erased_account_address_is_a_valid_muxed_destination() {
    let s = r#"#[contract] pub fn route(a:Address)->MuxedAddress
        requires { true } ensures { result.address()==a && result.id().is_none() }
        { a.to_val().as_type() }"#;
    assert!(model(s).contains("route"));
}

#[test]
fn a_muxed_address_may_include_an_id_that_prevents_a_plain_downcast() {
    let error = proof_error(
        r#"#[contract] pub fn unwrap(a:MuxedAddress)->Address
        requires { true } { a.to_val().as_type() }"#,
    );
    assert!(error.contains("under the stated preconditions"), "{error}");
}

#[test]
fn boxing_does_not_hide_the_length_of_a_fixed_byte_array() {
    let s = r#"#[contract] pub fn buffer(hash:BytesN<32>)->Bytes
        requires { true } ensures { result.len()==32 }
        { hash.to_val().as_type() }"#;
    assert!(model(s).contains("buffer"));
}

#[test]
fn erasing_an_optional_number_does_not_remove_the_void_case() {
    let error = proof_error(
        r#"#[contract] pub fn unwrap(n:Option<u32>)->u32
        requires { true } { n.to_val().as_type() }"#,
    );
    assert!(error.contains("under the stated preconditions"), "{error}");
}

#[test]
fn a_record_key_needs_a_round_trip_before_positional_membership_can_be_assumed() {
    let s = r#"#[contracttype] pub struct Bucket { pub id:u32 }
    #[contract] pub fn first(m:Map<Bucket,u32>)->Bucket
        ensures { result.id == host::map_key_by_pos(m,0).id }
        { host::map_key_by_pos(m,0) }"#;
    assert!(model(s).contains("first"));
    // The scalar-key inverse does not cover arbitrary record decoders.
    // Membership must remain an explicit fact for a re-encoded record.
    let unsupported = s.replace("result.id == host::map_key_by_pos(m,0).id", "m.has(result)");
    assert!(proof_error(&unsupported).contains("ensures"));
}
