use crate::{diagnostic, model, proof_error};

#[test]
fn bounds_use_wasm_usize_and_get_does_not_trap() {
    model(
        r#"#[contract]pub fn run(left:u32,right:u32)->u32
       ensures {result==if left<=right && right<=4 {right-left} else {9}}
    {
        let row=[1u32,2,3,4];
        row.get(left as usize..right as usize).map(|s| s.len() as u32).unwrap_or(9)
    }"#,
    );
    model(
        r#"#[contract]pub fn run(end:u32)->bool
       ensures {result==(end<4)}
    { [1u32;4].get(..=end as usize).is_some() }"#,
    );
    model(
        r#"#[contract]pub fn run(start:u32)->u32 traps_if {start>3} {
       let a=[5u32,4,2];
       let tail=&a[start as usize..];
       tail.len() as u32
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
       let a=[5u32,4,2];
       let b=&a[1..];
       b[0]==4 && b.first().copied()==Some(4) && b.last().copied()==Some(2)
           && !b.contains(&5) && b.contains(&2) && a[1..1].is_empty()
           && a[1..1].last().is_none() && a[1..=2].iter().copied().sum::<u32>()==6
    }"#,
    );
}

#[test]
fn multiple_edits_write_to_original_indices() {
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[1u32,2,3,4];
        let mut index=0usize;
        let b=&mut a[{index+=1;index}..3];
        b[0]+=1;
        b.swap(0,1);
        b[1]=8;
        a[0]==1 && a[1]==3 && a[2]==8 && a[3]==4 && index==1
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[1u32,2,3,4];
        *a.first_mut().unwrap()+=2;
        *a.last_mut().expect("last")=1;
        if let Some(item)=a.get_mut(1){*item+=3;}
        let next=a.get_mut(2).map(|n|{*n+=1;*n});
        let r=a.get_mut(1..3).unwrap();
        r.reverse();
        a[0]==3 && a[1]==4 && a[2]==5 && a[3]==1 && next==Some(4)
    }"#,
    );
    model(
        r#"#[contract]pub fn run(i:u32)->bool ensures {result==(i>=2)} {
        let mut a=[1u32,3];
        a.as_mut_slice().get_mut(i as usize).is_none()
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[1u8,2,3,4];
        if let Some(middle)=a.get_mut(1..3){middle.fill(7u8);}
        a[0]==1 && a[1]==7 && a[2]==7 && a[3]==4
    }"#,
    );
}

#[test]
fn comparison_with_a_prefix_or_suffix_is_short_circuiting() {
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let row=[2u32,5,8];
        let short=&row[1..];
        row.starts_with(&[2]) && short.ends_with(&[5,8]) && row.ends_with(short)
        && short.starts_with(&[]) && !short.starts_with(&[5u32,8,0])
        && short.strip_prefix(&[5]).unwrap().first().copied()==Some(8)
        && row.strip_suffix(&[8]).unwrap().len()==2 && row.strip_prefix(&[0]).is_none()
    }"#,
    );
}

#[test]
fn overlapping_copies_rotations_and_swaps_keep_output_lengths() {
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[1u32,2,3,4];
        a.copy_within(..3,1);
        a.rotate_left(1);
        a.rotate_right(2);
        a[0]==3 && a[1]==1 && a[2]==1 && a[3]==2
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[1u32,2,3];
        let mut b=[6u32,7];
        let head=&mut a[..2];
        head.swap_with_slice(&mut b);
        let mut n=0u32;
        b.fill_with(||{n+=1;n*2});
        a[0]==6 && a[1]==7 && a[2]==3 && b[0]==2 && b[1]==4 && n==2
    }"#,
    );
    model(
        r#"#[contract]pub fn run(size:u32)->u32 traps_if {size!=2} {
        let mut a=[0u32;2];
        let b=[1u32,2,3];
        a.clone_from_slice(&b[..size as usize]);
        a[1]
    }"#,
    );
    model(
        r#"#[contract]pub fn run(i:u32) traps_if {i>2} {
        let mut a=[1u8,2,3,4];
        a.copy_within(2..=3,i as usize);
    }"#,
    );
    assert!(proof_error("#[contract]pub fn run()->u32 ensures {result==2} {let mut a=[1u32,2,3];a.rotate_right(1);a[0]}").contains("run"));
}

#[test]
fn invalid_slice_borrows_and_updates_fail_before_emission() {
    for (body, want) in [
        ("let a=x.as_slice().first_mut().unwrap();", "shared slice"),
        (
            "let mut n=3u32;let _=n.first_mut().unwrap();",
            "array or slice",
        ),
        ("let _=x.get_mut().is_some();", "1 arguments"),
        ("let a=&mut x[..];x[1]=2;a[0]=3;", "already mutably"),
        ("x.swap_with_slice(&mut x);", "distinct"),
        ("let y=[true,false];x.copy_from_slice(&y);", "element type"),
        ("x.fill_with(|| {x[0]=9;1});", "already mutably"),
        ("let y=&x[..];y.map(|v| v);", "unsupported array"),
        ("x.copy_within(0,1);", "invalid array"),
        ("x.rotate_left();", "invalid array"),
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn wrong(){{let mut x=[1u32,2];{body}}}"
        ));
        assert!(msg.contains(want), "{body}: {msg}");
    }
    assert!(
        diagnostic("#[contract]pub fn wrong(mut x:u32) ensures {x.get_mut(0).is_some()} {}")
            .contains("mutable views")
    );
}

#[test]
fn three_way_ordering_and_lazy_tie_breakers() {
    model(
        r#"use core::cmp::Ordering;
        #[contract]pub fn run(a:i32,b:i32)->bool ensures {result} {
        let c=a.cmp(&b);
        let d=a.partial_cmp(&b).unwrap();
        let mut ties=0u32;
        let order=c.then_with(||{ties+=1; Ordering::Less}).then({ties+=1; Ordering::Greater});
        c==d && c.is_eq()==(a==b) && c.is_ne()==(a!=b) && c.is_lt()==(a<b) && c.is_ge()==(a>=b)
             && c.is_le()==(a<=b) && c.is_gt()==(a>b) && c.reverse()==b.cmp(&a)
             && order.is_lt()==(a<=b) && ties==(if a==b {2} else {1})
    }"#,
    );
    model(
        r#"use core::cmp::Ordering::{Less,Equal,Greater as Above};
        #[contract]pub fn run(a:bool,b:bool)->u32 ensures {result==if a==b {0} else if a{2}else{1}} {
            match a.cmp(&b){Less=>1, Equal=>0, Above=>2}
    }"#,
    );
    model(
        r#"use core::{mem::take, cmp::{min,max}, array::from_fn, pin::Pin};
        #[contract]pub fn run()->bool ensures {result} {
            let mut a:[u32;2]=from_fn(|i|i as u32);
            let x=take(&mut a[1]);
            let y=Some(3u32);
            a[1]==0 && min(x,2)==1 && max(x,2)==2 && *Pin::new(&y).as_pin_ref().unwrap()==3
    }"#,
    );
}

#[test]
fn search_handles_ties_misses_and_the_empty_interval() {
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
      let a=[1u32,3,3,3,8];
      let mut n=0u32;
      let k=a.binary_search_by(|v|{n+=1;v.cmp(&3)});
      k.ok()==Some(3usize) && n==4 && a.binary_search(&2).err()==Some(1usize)
        && a.binary_search_by_key(&8u32, |v| *v).ok()==Some(4usize)
        && a.partition_point(|v| *v<=3)==4 && a[..0].binary_search(&9).err()==Some(0usize)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let a:[u32;0]=[];
        a.is_sorted() && a.binary_search(&2).is_err() && a.partition_point(|v|*v==0)==0
    }"#,
    );
}

#[test]
fn sort_stops_at_the_first_inversion_and_rebuilds_the_window() {
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[3u32,1,2];
        let mut calls=0u32;
        let bad=a.is_sorted_by_key(|v|{calls+=1;*v});
        a.sort_unstable();
        !bad && calls==2 && a.is_sorted() && a[0]==1 && a[1]==2 && a[2]==3
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[9i32,1,-4,8,2];
        let w=&mut a[1..4];
        w.sort_unstable_by(|x,y|y.cmp(x));
        let sorted=w.is_sorted_by(|x,y|x>=y); sorted && a[0]==9 && a[1]==8 && a[2]==1 && a[3]==-4 && a[4]==2
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[22u32,12,31,30];
        a.sort_unstable_by_key(|n|*n%10);
        a[0]==30 && a[1]==31 && a[2]==22 && a[3]==12
    }"#,
    );
}

#[test]
fn invalid_orderings_and_large_expansions_fail_cleanly() {
    for (body,want) in [
       ("let _=Some(1u32).cmp(&Some(2u32));","integer comparison"),
       ("let _=1u32.cmp(&2).is_ne(1);","on Ordering"),
       ("let _=a.binary_search();","invalid slice search"),
       ("let _=a.is_sorted(true);","invalid is_sorted"),
       ("a.sort_unstable(false);","invalid sort_unstable"),
       ("let mut b=[1u32;21];b.sort_unstable();","at most 20"),
       ("let mut b=[1u32;20]; b.sort_unstable_by(|x,y|x.cmp(y).then(x.cmp(y)).then(x.cmp(y)).then(x.cmp(y)).then(x.cmp(y)));", "too many instructions"),
       ("let _=match 1u32.cmp(&2){Other::Type=>0,_=>1};","Ordering variant"),
    ]{
       let msg=diagnostic(&format!("#[contract]pub fn wrong(){{let mut a=[1u32;3];{body}}}"));
       assert!(msg.contains(want),"{body}: {msg}");
    }
}

#[test]
fn different_comparison_spellings_select_the_same_proof_path() {
    let rt = model(
        r#"#[contract]pub fn run(a:i32,b:i32)->u32
        ensures {result==if a==b {1} else {0}}
    {
        let mut n=0u32;
        let _=a.cmp(&b).then_with(||{n+=1;core::cmp::Ordering::Equal});
        n
    }"#,
    );
    assert!(rt.contains("requires { (0 + 1)"), "{rt}");
    assert!(!rt.contains("result ≡ v0"), "{rt}");
}

#[test]
fn typed_ranges_and_element_updates_remain_local() {
    model(
        r#"use core::cmp::Ordering;
    #[contract]pub fn run()->bool ensures {result} {
        let mut a=[1u32;3];
        let w:&mut [u32]=&mut a[1..];
        w[1]=9;
        let h:&[u32]=&a[0..2];
        let nums:&[u32]=&[1,9];
        let copies:&[u32]=&[1;2];
        let b:&[u32;2]=&[1,2];
        let inner:&u32=&b[1];
        let ord:Ordering=h[1].cmp(&a[2]);
        let mut text=[65u8,66];
        text[1].make_ascii_lowercase();
        let mut item=1u32;let r=&mut item;
        let r=*r;
        r==1 && a[0]==1 && h.starts_with(copies) && a.ends_with(nums)
         && copies.ends_with(&[1;2]) && ord==Ordering::Less && text[1]==98 && *inner==2 && [3u32;1][0].wrapping_add(1)==4
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->u32 ensures {result==n} {
        let p=(n,0u32);
        let v=#[bounded(1)] loop {break p.0;};
        v
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut a=[2u32,1,3];
        a[1..].copy_from_slice(&[6,5]);
        a[..].sort_unstable();
        a[0]==2 && a[1]==5 && a[2]==6
    }"#,
    );
}

#[test]
fn invalid_local_receivers_and_types_never_reach_host_calls() {
    for (body,want) in [
        ("let x:&[u32]=3u32;","array or slice initializer"),
        ("let x:&[bool]=&a[..];","slice element type"),
        ("let x:&mut [bool]=&mut a[..];","annotate this local"),
        ("let x:&mut [u32]=&a[..];","shared reference directly"),
        ("let x:u32=&mut a[0];","annotate this local"),
        ("let _=a.is_sorted_by(|x,y| *x+*y);","expected Bool"),
        ("a.sort_unstable_by(|x,y|*x<=*y);","expected Ordering"),
        ("let _=a.no_field.is_some();","unknown field"),
        ("let i=2u32;let _=i[0].is_some();","get_unchecked"),
        ("a.first_mut().unwrap().reverse();","mutable receiver"),
        ("let mut xs=[1u32;256]; xs.fill_with(||{let mut m=2u32; m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m+=1;m});","callback expands"),
    ]{
        let msg=diagnostic(&format!("#[contract]pub fn wrong(){{let mut a=[1u32,2];{body}}}"));
        assert!(msg.contains(want),"{body}: {msg}");
    }
    let msg=diagnostic("#[contract]pub struct C;#[contractimpl]impl C{pub fn run(e:Env,a:i32,b:i32){e.storage().persistent().set(&a,&a.cmp(&b));}}");
    assert!(msg.contains("Ordering is a local"), "{msg}");
}

#[test]
fn ordering_can_also_be_a_contract_enum() {
    model("#[contracttype]pub enum Ordering{Up=1,Down=2} #[contract]pub fn run()->bool ensures {result}{Ordering::Up!=Ordering::Down}");
}

#[test]
fn duplicate_search_replays_the_exact_candidate_sequence_and_last_probe() {
    // Repeating the same position is observable when the comparator
    // changes captured state. The last probe visits the rightmost tie.
    let source = r#"#[contract]pub fn run()->(u32,u32)
        reads {}
        ensures {result.0 == 3 && result.1 == 32606032}
    {
        let row=[10u32,30,31,32,60,90];
        let mut probes=0u32;
        let answer=row.binary_search_by(|v|{
            probes=probes*100+*v;
            (*v/10).cmp(&3u32)
        });
        (answer.unwrap() as u32,probes)
    }"#;
    model(source);
    let bad = proof_error(&source.replace("32606032", "326032"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn sorted_key_scan_skips_the_tail_including_its_trapping_callback() {
    let source = r#"#[contract]pub fn run(n:u32)->(bool,u32)
        traps_if {n>4}
        ensures {result.0==(n<2)}
        ensures {result.1==if n<2 {n} else {2}}
    {
        let row=[3u32,2,0,5];
        let mut calls=0u32;
        let sorted=row[..n as usize].is_sorted_by_key(|x|{
            calls+=1;
            assert!(*x!=0);
            *x
        });
        (sorted,calls)
    }"#;
    model(source);
    let bad = proof_error(&source.replace("else {2}", "else {3}"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn partition_predicate_preserves_probe_order_and_the_nonempty_endpoint() {
    let source = r#"#[contract]pub fn run(inclusive:bool)->(u32,u32)
        reads {}
        ensures { result.0 == if inclusive {4} else {1} }
        ensures { result.1 == if inclusive {32606032} else {32303010} }
    {
        let row=[10u32,30,31,32,60,90];
        let mut probes=0u32;
        let edge=row.partition_point(|v|{
            probes=probes*100+*v;
            if inclusive {*v<=32} else {*v<30}
        });
        (edge as u32,probes)
    }"#;
    model(source);
    let bad = proof_error(&source.replace("*v<=32", "*v<32"));
    assert!(bad.contains("ensures"), "{bad}");

    // Even with a large backing array the empty slice does no work.
    // A singleton makes exactly one call to the final predicate.
    let edge = r#"#[contract]pub fn run()->bool ensures {result} {
        let row=[1u32,3,3,3,6,9];
        let mut visits=0u32;
        let none=row[..0].partition_point(|v|{visits+=1;*v<2});
        let one=row[..1].partition_point(|v|{visits+=1;*v<2});
        none==0 && one==1 && visits==1
    }"#;
    model(edge);
    let bad = proof_error(&edge.replace("visits==1", "visits==0"));
    assert!(bad.contains("ensures"), "{bad}");
}
