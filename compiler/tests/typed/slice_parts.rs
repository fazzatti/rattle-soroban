use crate::{diagnostic, model, proof_error};

#[test]
fn a_saved_back_edge_is_optional_and_uses_the_selected_snapshot() {
    let contract = r#"#[contract]pub fn edge(a:u32,b:u32,n:u32)->u32
        traps_if { n>2 }
        ensures { n!=0 || result==77 }
        ensures { n!=1 || result==a }
        ensures { n!=2 || result==b }
    {
        let row=[91u32,a,b];
        let tail=&row[1..];
        let part=&tail[..n as usize];
        part.last().copied().unwrap_or(77)
    }"#;
    model(contract);
    assert!(
        proof_error(&contract.replace("result==b", "result==a")).contains("Verification failed")
    );
    model(
        r#"#[contract]pub fn fold()->bool ensures { result } {
        let mut calls=0u32;
        let row=[b'Q',b'['];
        let ok=row.eq_ignore_ascii_case(&{calls+=1;[b'q',b'[']});
        let shorter=row.eq_ignore_ascii_case(&{calls+=1;[b'q']});
        ok && !shorter && !row.eq_ignore_ascii_case(&[b'q',b'{']) && calls==2
    }"#,
    );
}

#[test]
fn fixed_array_views_check_the_exact_width_or_an_edge() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==26}{
        let values=[2u32,3,5,7];
        let all=values.as_slice().as_array::<4>().unwrap();
        let first=values.first_chunk::<2>().unwrap();
        let last=values.last_chunk::<2>().unwrap();
        assert!(values.first_chunk::<5>().is_none());
        assert!(values.last_chunk::<0>().is_some());
        assert!(values.as_slice().as_array::<2>().is_none());
        all[3]+first[1]+last[0]+last[1]+values.first_chunk::<1>().unwrap()[0]+2
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==5}{
        let data=[1u8,2,3];
        let piece=*data.last_chunk::<2>().unwrap();
        piece[0] as u32 + piece[1] as u32
    }"#,
    );
}

#[test]
fn mutable_array_views_write_back_the_selected_range() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==2184}{
        let mut row=[1u32,2,3,4];
        let part=row.first_chunk_mut::<2>().unwrap();
        part.reverse();
        if let Some(end)=row.last_chunk_mut::<2>() {end[0]=8;}
        let all=row.as_mut_slice().as_mut_array::<4>().unwrap();
        all[3]=all[0]+all[1]+1;
        assert!(row.last_chunk_mut::<5>().is_none());
        row[0]*1000+row[1]*100+row[2]*10+row[3]
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==9}{
        let mut row=[1u32,2,3];
        let value=row.last_chunk_mut::<1>().map(|x|{x[0]=9;x[0]});
        assert!(value==Some(9u32));
        row[2]
    }"#,
    );
}

#[test]
fn a_checked_boundary_is_optional_while_an_unchecked_split_traps() {
    model(
        r#"#[contract]pub fn run(at:u32)->u32 traps_if{at>3} ensures{result==3}{
        let row=[1u32,2,3];
        let (a,b)=row.split_at(at as usize);
        (a.len()+b.len()) as u32
    }"#,
    );
    model(
        r#"#[contract]pub fn run(at:u32)->bool ensures{result==(at<=3)}{
        let row=[1u32,2,3];
        row.split_at_checked(at as usize).is_some()
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==516}{
        let row=[1u32,4,5,6];
        let (a,b)=row.split_at_checked(2).expect("middle");
        let (&last,prior)=b.split_last().unwrap();
        let (head,rest)=a.split_first().unwrap();
        prior[0]*100+*head*10+last
    }"#,
    );
}

#[test]
fn split_loans_end_only_after_both_last_uses_and_never_clobber_a_sibling() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==2841}{
        let mut row=[1u32,2,3,4];
        let (left,right)=row.split_at_mut(2);
        left.reverse();
        right.reverse();
        left[1]=8;
        right[1]=left[0]-1;
        row[0]*1000+row[1]*100+row[2]*10+row[3]
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==938}{
        let mut row=[1u32,2,3];
        let (head,rest)=row.split_first_mut().unwrap();
        *head=9;
        rest.reverse();
        let (end,before)=row.split_last_mut().unwrap();
        *end=8;
        before[0]*100+before[1]*10+*end
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==86}{
        let mut row=[1u32,2,3,4];
        if let Some((first,last))=row.split_at_mut_checked(2){
            first[1]=8;
            last[0]=6;
        }
        row[1]*10+row[2]
    }"#,
    );
}

#[test]
fn fixed_chunks_and_remaining_slices_keep_the_standard_tuple_order() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==4321}{
        let mut row=[1u32,2,3,4];
        let (first,rest)=row.split_first_chunk_mut::<2>().unwrap();
        first.reverse();
        rest.reverse();
        let (rest,last)=row.split_last_chunk_mut::<2>().unwrap();
        rest.swap_with_slice(last);
        let (first,rest)=row.split_first_chunk::<2>().unwrap();
        let (before,last)=rest.split_last_chunk::<1>().unwrap();
        first[0]*1000+first[1]*100+before[0]*10+last[0]
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==8}{
        let mut row=[1u32,2,3];
        let Some((first,rest))=row.split_first_mut() else{return 0;};
        *first=rest[0]+rest[1];
        let value=match row.split_last(){Some((&n,before))=>n+before[0],None=>0};
        value
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==19}{
        let mut row=[1u32,2,3];
        let picked=row.split_last_mut().map(|(last,rest)|{rest[1]=*last;*last=8;rest[1]+*last}).unwrap();
        let check=row.split_at_checked(0).map_or(0,|(_,right)|right[2]);
        picked+check
    }"#,
    );
}

#[test]
fn case_and_whitespace_are_ascii_only_and_do_not_change_slice_lengths() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut b=[9u8,65,11,90,32];
        assert!(b.is_ascii());
        let part=b.trim_ascii();
        assert!(part.len()==3 && part[1]==11);
        assert!(b.trim_ascii_start().len()==4 && b.trim_ascii_end().len()==4);
        b.make_ascii_lowercase();
        let lower=b[1];
        let mid=&mut b[1..4];
        mid.make_ascii_uppercase();
        b.eq_ignore_ascii_case(&[9u8,97,11,122,32]) && b[1]==65 && lower==97
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut a=[255u8,122,13];
        a.make_ascii_uppercase();
        assert!(!a.is_ascii() && a[0]==255 && a[1]==90);
        let b=[32u8,9,10];
        b.trim_ascii().is_empty() && !a.eq_ignore_ascii_case(&[255u8]) &&
           !b.eq_ignore_ascii_case(&[32u8,9,12])
    }"#,
    );
}

#[test]
fn windows_and_fixed_chunk_iterators_keep_their_ordinals_in_both_directions() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==234}{
        let values=[1u32,2,3,4];
        assert!(values.windows(2).count()==3 && values.windows(5).next().is_none());
        values.array_windows::<2>().fold(0u32,|s,w|s*10+w[1])
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==531}{
        let row=[1u32,2,3,4,5];
        assert!(row.chunks(usize::MAX).count()==1);
        assert!(row.chunks_exact(2).len()==2);
        row.chunks(2).rev().fold(0u32,|s,w|s*10+w[0])
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==421}{
        let row=[1u32,2,3,4,5];
        assert!(row.rchunks_exact(2).remainder()[0]==1);
        assert!(row.chunks_exact(2).remainder()[0]==5);
        row.rchunks(2).fold(0u32,|s,w|s*10+w[0])
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32) traps_if {n==0}{
        let row=[1u32,2];
        let _=row.windows(n as usize).count();
    }"#,
    );
}

#[test]
fn mutable_chunks_change_only_current_disjoint_bytes() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==21435}{
        let mut row=[1u32,2,3,4,5];
        row.chunks_exact_mut(2).for_each(|chunk|chunk.reverse());
        assert!(row.chunks_exact_mut(2).into_remainder()[0]==5);
        row.into_iter().fold(0u32,|s,x|s*10+x)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==18888}{
        let mut row=[1u32,2,3,4,5];
        for chunk in row.rchunks_exact_mut(2){chunk.fill(8);}
        for chunk in row.chunks_mut(2){chunk[0]+=1;}
        for chunk in row.rchunks_mut(2){let i=chunk.len()-1;chunk[i]-=1;}
        row.into_iter().fold(0u32,|s,x|s*10+x)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==91}{
        let mut row=[1u32,2,3,4,5];
        let last=row.chunks_exact_mut(2).into_remainder();
        last[0]=9;
        row.rchunks_exact_mut(3).into_remainder().reverse();
        row[4]*10+row[1]
    }"#,
    );
    let err = proof_error(
        r#"#[contract]pub fn run()->u32 ensures{result==2}{
        let mut row=[1u32,2];let (a,b)=row.split_at_mut(1);b[0]=a[0];row[1]
    }"#,
    );
    assert!(err.contains("result"), "{err}");
}

#[test]
fn invalid_widths_aliases_and_lost_mutability_are_diagnosed() {
    for (source, reason) in [
        ("let v=row.first_chunk();", "constant width"),
        ("let v=row.last_chunk::<300>();", "at most"),
        ("let v=row.split_first::<1>();", "only a fixed"),
        ("let v=1u32.split_at(0);", "split a local"),
        ("let v=row.as_slice().split_at_mut(1);", "shared slice"),
        ("let v=row.split_at_mut(1);", "destructure both"),
        ("let (a,b)=row.split_at_checked(1);", "unwrap"),
        ("let (a,b)=row.split_at_checked(1)?;", "Option return"),
        ("let (a,b)=row.split_at(1).unwrap();", "unwrap"),
        (
            "let (a,b)=row.split_at_mut(1);a[0]=3;row[1]=4;b[0]=5;",
            "borrowed",
        ),
        ("let (a,a)=row.split_at(1);", "duplicate"),
        ("let (&a,b)=row.split_at_mut(1);", "bind a mutable"),
        (
            "let v=row.split_at_checked(1).map(|both|both);",
            "pair of names",
        ),
        (
            "let v=row.split_at_checked(1).map(move |(a,b)|a.len());",
            "ordinary split",
        ),
        (
            "let v=row.split_at_checked(1).map(unknown);",
            "destructure split",
        ),
        ("if let Some(parts)=row.split_first(){}", "destructure both"),
        ("if let Some((ref a,b))=row.split_first(){}", "names or _"),
        (
            "if let Some((a,b))|Some((a,b))=row.split_first_mut(){}",
            "separate arms",
        ),
        ("let x=row.is_ascii();", "u8 slice"),
        (
            "let x=row.as_slice().chunks_mut(2).count();",
            "shared slice",
        ),
        ("let x=1u32.chunks(2).next();", "array or slice"),
        ("let x=row.chunks::<2>(2).next();", "single width"),
        ("let x=row.chunks(2).remainder();", "exact chunks"),
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut row=[1u32,2]; {source} }}"
        ));
        assert!(msg.contains(reason), "{source}: {msg}");
    }
    let err = diagnostic(
        "#[contract]pub fn run() ensures { [1u32].first_chunk_mut::<1>().is_some() } {}",
    );
    assert!(err.contains("mutable views"), "{err}");
}

#[test]
fn grouping_in_either_direction_keeps_inner_row_order_and_the_remainder() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==12345}{
        let row=[1u32,2,3,4,5];
        let (groups,r)=row.as_chunks::<2>();
        let (l,tail)=row.as_rchunks::<2>();
        assert!(groups.len()==2 && tail.len()==2);
        assert!(l[0]==1 && r[0]==5 && tail[0][0]==2);
        groups[0][0]*10000+groups[0][1]*1000+tail[0][1]*100+groups[1][1]*10+tail[1][1]
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==234}{
        let values=[1u32,2,3,4,5];
        let part=&values[1..4];
        let (full,tail)=part.as_chunks::<2>();
        let flat=full.as_flattened();
        assert!(flat.len()==2 && tail.len()==1);
        flat[0]*100+flat[1]*10+tail[0]
    }"#,
    );
}

#[test]
fn nested_updates_propagate_across_mutable_group_and_flatten_views() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==92185}{
        let mut row=[1u32,2,3,4,5];
        let (head,tail)=row.as_chunks_mut::<2>();
        head[0][0]=9;
        tail[0]=6;
        head[1][0]-=2;
        let (left,right)=row.as_rchunks_mut::<2>();
        right[1][0]=8;
        right[1][1]-=1;
        assert!(left[0]==9);
        row.into_iter().fold(0u32,|s,x|s*10+x)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==4821}{
        let mut row=[[1u8,2],[3u8,4]];
        let flat=row.as_flattened_mut();
        flat.reverse();
        flat[1]=8;
        row.as_flattened().iter().fold(0u32,|s,v|s*10+*v as u32)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==12845}{
        let mut row=[1u32,2,3,4,5];
        let (h,_)=row.as_chunks_mut::<2>();
        let flat=h.as_flattened_mut();
        flat[2]=8;
        row.into_iter().fold(0u32,|s,x|s*10+x)
    }"#,
    );
}

#[test]
fn row_view_widths_and_capacities_are_checked_before_expansion() {
    for (op, reason) in [
        ("row.as_chunks::<0>()", "nonzero"),
        ("row.as_flattened()", "fixed arrays"),
        ("row.as_flattened::<2>()", "infers"),
        ("[1u32;65].as_chunks::<1>()", "at most 64"),
        ("row.as_chunks()", "constant width"),
        ("row.as_slice().as_rchunks_mut::<2>()", "shared slice"),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn run(){{let row=[1u32,2]; let v={op};}}"
        ));
        assert!(err.contains(reason), "{op}: {err}");
    }
}

#[test]
fn intact_pairs_wildcards_reversed_windows_and_empty_chunks() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==32}{
        let x=[1u32,2,3];
        let pair=x.split_at(1);
        assert!(pair.0[0]==1 && pair.1[0]==2);
        if let Some((_,tail))=x.split_first() {assert!(tail.len()==2);}
        if let Some(_)=x.split_last() {assert!(x[2]==3);}
        x.as_slice().windows(2).rev().fold(0u32,|s,p|s*10+p[1])
    }"#,
    );
    model(
        r#"#[contract]pub fn run(skip:bool) traps_if{!skip}{
        if !skip {let a=[1u32,2];let _=a.chunks(0).count();}
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==3}{
        let (x,y)=(1u32,2u32) else{return 0;};
        x+y
    }"#,
    );
}

#[test]
fn nested_patterns_and_remainders_require_the_right_receiver() {
    for (source, reason) in [
        ("let (a,b)=row.split_first().unwrap(4);", "unwrap expects"),
        ("let v=row.into_remainder();", "unsupported"),
        ("let v=row.iter().into_remainder();", "unsupported"),
        ("if let Ok((x,y))=row.split_first(){}", "does not match"),
    ] {
        let message = diagnostic(&format!(
            "#[contract]pub fn run(){{let row=[1u32,2];{source}}}"
        ));
        assert!(message.contains(reason), "{source}: {message}");
    }
}

#[test]
fn a_literal_too_large_for_private_words_keeps_its_host_representation() {
    model("#[contract]pub fn run()->u32 ensures{result==77}{let a=[77u8;8193];let b=&a[..1];b[0] as u32}");
}

#[test]
fn predicate_scans_preserve_empty_fields_and_inclusive_delimiters() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==0x1211}{
        let x=[0u32,9,0,0];
        x.split(|&v|v==0).fold(0u32,|s,a|s*16+a.len() as u32+1)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==121}{
        let x=[0u32,9,0,0];
        x.split_inclusive(|v|*v==0).fold(0u32,|s,a|s*10+a.len() as u32)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==12}{
        let x=[1u32,0,2];
        x.split_inclusive(|v|*v==0).rev().fold(0u32,|s,a|s*10+a.len() as u32)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let x=[0u32;0];
        x.split(|_|true).count()==1 && x.split_inclusive(|_|true).next().is_none() &&
        x.chunk_by(|a,b|a==b).count()==0
    }"#,
    );
}

#[test]
fn counted_scans_do_not_test_delimiters_in_the_final_piece() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==212}{
        let row=[2u32,0,3,0];
        let mut calls=0u32;
        let widths=row.splitn(2,|v|{calls+=1;*v==0}).fold(0u32,|s,p|s*10+p.len() as u32);
        calls*100+widths
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==103}{
        let row=[2u32,0,3,0];
        let mut calls=0u32;
        let widths=row.rsplitn(2,|v|{calls+=1;*v==0}).fold(0u32,|s,p|s*10+p.len() as u32);
        calls*100+widths
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let row=[1u32,2];
        let mut calls=0u32;
        let none=row.splitn(0,|_|{calls+=1;true}).count();
        let all=row.rsplitn(1,|_|{calls+=1;true}).next().unwrap();
        let first=row.split(|_|{calls+=1;true}).next().unwrap();
        none==0 && all.len()==2 && first.is_empty() && calls==1
    }"#,
    );
}

#[test]
fn grouping_compares_adjacent_elements_in_index_order_on_reverse_traversal() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==322}{
        let x=[2u32,1,3];
        let mut seen=0u32;
        let out=x.chunk_by(|&a,&b|{seen=seen*10+b;a<b}).rev().fold(0u32,|s,p|s+p.len() as u32);
        seen*10+out+9
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==12}{
        let x=[1u32,2,7,7];
        let mut calls=0u32;
        let last=x.chunk_by(|a,b|{calls+=1;a==b}).last().unwrap();
        calls*5+last.len() as u32
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let x=[1u32,2];
        let a=x.chunk_by(|a,b|a==b).size_hint();
        let b=x.splitn(2,|v|*v==1).size_hint();
        let c=x.rsplit(|v|*v==1).size_hint();
        a.0==1 && a.1==Some(2u32) && b.0==1 && b.1==Some(2u32) && c.1==Some(3u32)
    }"#,
    );
}

#[test]
fn mutable_scans_write_only_the_yielded_interval() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==902}{
        let mut x=[1u32,0,2];
        for part in x.split_mut(|&n|n==0) {part.fill(9);break;}
        x[0]*100+x[1]*10+x[2]
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==909}{
        let mut x=[1u32,0,2];
        for p in x.split_inclusive_mut(|&n|n==0){p[0]=8;}
        x.rsplitn_mut(2,|v|*v==0).for_each(|v| v.reverse());
        x.chunk_by_mut(|&a,&b|a>b).for_each(|p|{p[0]+=1;});
        x[0]*100+x[1]*10+x[2]
    }"#,
    );
}

#[test]
fn predicate_sources_reject_incompatible_widths_and_directions() {
    for (expr, reason) in [
        ("v.splitn(1, |x|*x==0).rev().count()", "rsplitn"),
        ("v.chunk_by(|x|true).count()", "2"),
        ("v.rsplit(|x|0u32).count()", "Bool"),
        ("v.split().count()", "expects 1"),
        ("v.split(|_|true).len()", "exact"),
        ("v.split_mut(|_|true).next()", "mutable iterator"),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut v=[1u32,2];let n={expr};}}"
        ));
        assert!(err.contains(reason), "{expr} {err}");
    }
}
