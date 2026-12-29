//! Local Rust pattern searches retain byte offsets and lazy callbacks.
use crate::{diagnostic, model, proof_error};

fn yes(body: &str) {
    model(&format!(
        "#[contract] pub fn test()->bool ensures{{result}} {{ {body} }}"
    ));
}

#[test]
fn utf8_search_positions_are_bytes_and_substrings_can_overlap() {
    yes(r#"let s="éabaaba";s.find("aba")==Some(2) && s.rfind("aba")==Some(5)"#);
    yes(r#""ababa".find("aba")==Some(0) && "ababa".rfind("aba")==Some(2)"#);
    yes(r#""ab".find("abc").is_none() && "ab".rfind("abc").is_none() && !"ab".contains("bc")"#);
    yes(r#""ñπ".find('π')==Some(2) && "ñπ".rfind('ñ')==Some(0) && "aπ".contains('π')"#);
    yes(r#""aπ".rfind("")==Some(3) && "".find("")==Some(0) && "".find('x').is_none()"#);
    assert!(proof_error(
        r#"#[contract] pub fn run()->u32 ensures{result==1}{"éx".find('x').unwrap() as u32}"#
    )
    .contains("run"));
}

#[test]
fn prefix_suffix_and_both_split_once_directions() {
    yes(r#"let s="id/ab/4"; let(a,b)=s.split_once('/').unwrap();a=="id" && b=="ab/4""#);
    yes(r#"let(a,b)="id/ab/4".rsplit_once("/").unwrap();a=="id/ab" && b=="4""#);
    yes(r#"let(a,b)="π".split_once("").unwrap();a.is_empty() && b=="π""#);
    yes(r#"let(a,b)="π".rsplit_once("").unwrap();b.is_empty() && a=="π""#);
    yes(r#""abc".strip_prefix("ab").unwrap()=="c" && "abc".strip_suffix('c').unwrap()=="ab""#);
    yes(
        r#""a".strip_suffix("aa").is_none() && "".strip_prefix("x").is_none() && "".ends_with("")"#,
    );
    yes(r#""éA".starts_with('é') && "éA".ends_with('A') && !"ab".starts_with("b")"#);
    yes(r#""x".split_once('y').is_none() && "x".rsplit_once('y').is_none()"#);
}

#[test]
fn patterns_are_captured_once_and_stop_at_the_first_match() {
    yes(r#"
        let mut seen=0u32;
        let index="a#x".find(|ch| { seen+=1; ch=='#' });
        index==Some(1)&&seen==2
    "#);
    yes(r#"
        let mut seen=0u32;
        let mut marker=|ch:char|{seen+=1;ch==':'};
        "a:b".rfind(&mut marker)==Some(1)&&seen==2
    "#);
    yes(r#"
        let mut seen=0u32;
        let s="éZ";
        let cut=s.trim_matches(|c| {seen+=1;c=='Z'});
        cut=="é" && seen==2
    "#);
    yes(r#"let marks=['x','π']; "éπ".find(marks)==Some(2) && "x".contains(&marks[..])"#);
    model(
        r#"fn digit(c:char)->bool{c.is_ascii_digit()}
        #[contract]pub fn run()->u32 ensures{result==2}{"×1".find(digit).unwrap() as u32}"#,
    );
    yes(r#"let p="xx"; "abcxx".rfind(p)==Some(3) && "a".find(p).is_none()"#);
    yes(r#"let s="abcd";let p=&s[..0];s.strip_prefix(p).unwrap()==s&&s.rfind(p)==Some(4)"#);
}

#[test]
fn trims_keep_unicode_boundary_and_predicate_order() {
    yes(r#""\u{2003}a \t".trim()=="a" && "\u{a0}".trim().is_empty()"#);
    yes(r#"" π ".trim_start()=="π " && " π ".trim_end()==" π""#);
    yes(r#"" x ".trim_left()=="x " && " x ".trim_right()==" x""#);
    yes(r#""axbxx".trim_right_matches('x')=="axb" && "xxa".trim_left_matches('x')=="a""#);
    yes(r#""ababa".trim_start_matches("ab")=="a" && "ababa".trim_end_matches("ba")=="a""#);
    yes(r#""a".trim_start_matches("")=="a" && "π".trim_end_matches("")=="π""#);
    yes(r#""0042".trim_start_matches('0')=="42" && " A ".trim_matches(char::is_whitespace)=="A""#);
}

#[test]
fn a_pattern_requires_a_valid_element_and_direction() {
    for (expr, why) in [
        (r#""x".contains(2u32)"#, "pattern"),
        (r#""x".trim_matches("x")"#, "both ends"),
        (r#""x".find(char::is_ascii_digit)"#, "scalar"),
        (r#""x".starts_with()"#, "expects"),
        (r#""x".trim('x')"#, "expects"),
        (r#""x".rfind(|s| 1u32)"#, "Bool"),
    ] {
        let msg = diagnostic(&format!("#[contract]pub fn run(){{{expr};}}"));
        assert!(msg.contains(why), "{expr} {msg}");
    }
}

#[test]
fn ordinary_splits_keep_the_empty_edges_and_count_includes_the_tail() {
    yes(r#""/a//".split('/').count()==4"#);
    yes(r#""/a//".rsplit('/').nth(2).unwrap()=="a""#);
    yes(r#""a/b/c".splitn(2,'/').nth(1).unwrap()=="b/c""#);
    yes(r#""a/b/c".rsplitn(2,'/').nth(1).unwrap()=="a/b""#);
    yes(r#""ab".splitn(0,'a').next().is_none() && "".splitn(1,'a').count()==1"#);
    yes(r#""/a//".split_terminator('/').count()==3"#);
    yes(r#""/a//".rsplit_terminator('/').next().unwrap()=="""#);
    yes(r#""/a//".rsplit_terminator('/').nth(2).unwrap()=="""#);
    yes(r#""a:b:".split_inclusive(':').nth(1).unwrap()=="b:""#);
    yes(r#""a:b:".split_inclusive(':').rev().nth(1).unwrap()=="a:""#);
    yes(r#""".split_terminator('x').next().is_none() && "".split_inclusive('x').next().is_none()"#);
}
#[test]
fn matching_text_slices_and_indices_do_not_overlap() {
    yes(r#""ababa".matches("aba").count()==1"#);
    yes(r#""ababa".rmatches("aba").next().unwrap()=="aba""#);
    yes(r#"let(i,s)="ababa".rmatch_indices("aba").next().unwrap();i==2 && s=="aba""#);
    yes(r#"let(i,s)="éπ.".match_indices('π').next().unwrap();i==2 && s=="π""#);
    yes(r#""aab".matches(|ch|ch!='b').rev().count()==2"#);
    yes(r#""éx".split("").count()==4"#);
    yes(r#""éx".rsplit("").nth(2).unwrap()=="é""#);
    yes(r#""éx".split_terminator("").count()==3"#);
    yes(r#""".rsplit_terminator("").count()==1"#);
    yes(r#""éx".match_indices("").nth(1).unwrap().0==2"#);
    yes(r#"let t="aa"; "aaaa".matches(t).count()==2"#);
    yes(r#"let t="a"; "a".split(&t[..0]).count()==3"#);
}
#[test]
fn both_line_endings_and_separators_obey_rust_rules() {
    yes(r#""a\r\nb\n".lines().next().unwrap()=="a""#);
    yes(r#""a\r\nb\r".lines().rev().next().unwrap()=="b\r""#);
    yes(r#""a\r\nb\n".lines_any().rev().nth(1).unwrap()=="a""#);
    yes(r#""\n\n".lines().count()==2 && "".lines().next().is_none()"#);
    yes(r#"" a b ".split_whitespace().nth(1).unwrap()=="b""#);
    yes(r#""x\u{a0}y".split_whitespace().rev().next().unwrap()=="y""#);
    yes(r#""x\u{a0}y".split_ascii_whitespace().count()==1"#);
    yes(r#""\r\n \t".split_whitespace().next().is_none()"#);
}
#[test]
fn splitting_stops_before_an_unused_callback() {
    yes(r#"let mut visited=0u32;
        let mut parts="a:b".split(|c|{visited+=1;c==':'});
        let first=parts.next().unwrap();
        first=="a"&&visited==2"#);
    yes(r#"let mut visited=0u32;
        let n="a:b".splitn(1,|c|{visited+=1;c==':'}).count();
        visited==0 && n==1"#);
    yes(
        r#"let mut it="a:b".split(':'); let a=it.next().unwrap(); let b=it.next().unwrap();a=="a"&&b=="b"&&it.next().is_none()"#,
    );
    assert!(
        diagnostic(r#"#[contract]pub fn run(){ "aa".matches("a").rev().next(); }"#)
            .contains("reverse")
    );
    assert!(
        diagnostic(r#"#[contract]pub fn run(){ "aa".lines::<char>().count(); }"#).contains("infer")
    );
}

#[test]
fn field_positions_keep_tail_bytes_and_discard_only_impossible_indices() {
    yes(r#""//".split('/').nth(2).unwrap()=="" && "".rsplit('/').nth(0).unwrap()=="""#);
    yes(
        r#""/a/".split('/').nth_back(1).unwrap()=="a" && "x:".splitn(usize::MAX,':').nth(1).unwrap()=="""#,
    );
    yes(r#""//".split_terminator('/').nth(2).is_none() && "".lines().nth(0).is_none()"#);
    yes(r#""a\r\nb\r".lines().nth(1).unwrap()=="b\r" && "a\r\n".lines().nth(0).unwrap()=="a""#);
    yes(
        r#""a b c".split_ascii_whitespace().nth(2).unwrap()=="c" && "x ".split_whitespace().nth(1).is_none()"#,
    );
    yes(
        r#""a\u{a0}b".split_whitespace().nth(1).unwrap()=="b" && "a\u{a0}b".split_ascii_whitespace().nth(0).unwrap()=="a\u{a0}b""#,
    );
    yes(r#"let(i,s)="éé".match_indices("é").nth(1).unwrap(); i==2 && s=="é""#);
    yes(
        r#""...".rmatch_indices("..").nth(0).unwrap().0==1 && "...".matches("..").nth(1).is_none()"#,
    );
    yes(
        r#""x".split_terminator("long").nth(0).unwrap()=="x" && "".splitn(0,'/').nth(0).is_none()"#,
    );
    yes(r#""ab".split("").nth(3).unwrap()=="" && "".match_indices("").nth(0).unwrap().0==0"#);
    yes(r#"let h="x:y".split(':').size_hint(); h.0==0 && h.1.is_none()"#);
}

#[test]
fn field_misses_preserve_evaluation_callbacks_and_explicit_bounds() {
    yes(r#"let mut seen=0u32;
        let value=({seen=seen*10+1;"a:b"}).splitn({seen=seen*10+2;1usize},':')
            .nth({seen=seen*10+3;usize::MAX});
        value.is_none() && seen==123"#);
    yes(r#"let mut seen=0u32;
        let value="a:b".split(|c|{seen+=1;c==':'}).nth(usize::MAX);
        value.is_none() && seen==3"#);
    yes(r#"let mut seen=0u32;
        let value="a:b".split(':').map(|s|{seen+=1;s.len()}).nth(usize::MAX);
        value.is_none() && seen==2"#);
    yes(r#"let mut parts="a:b".split(':');
        parts.nth(usize::MAX).is_none() && parts.next().is_none()"#);
    model(
        r#"#[contract] pub fn run(n:u32)->bool traps_if{n!=0} ensures{result} {
        if n!=0 {
            let part=#[bounded(1)] "abc".split('/').nth(usize::MAX);
            return part.is_none();
        }
        true
    }"#,
    );
}
