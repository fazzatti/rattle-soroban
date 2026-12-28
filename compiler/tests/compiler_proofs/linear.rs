//! Private slice programs have no host oracle. Exercise the actual
//! memory operations, including misaligned addresses in the negative test.
use super::*;

#[path = "linear/edges.rs"]
mod edges;
#[path = "linear/endian.rs"]
mod endian;
#[path = "linear/inactive.rs"]
mod inactive;
#[path = "linear/indexed.rs"]
mod indexed;

#[path = "linear/exits.rs"]
mod exits;
#[path = "linear/fixed.rs"]
mod fixed;
#[path = "linear/growing.rs"]
mod growing;
#[path = "linear/search.rs"]
mod search;
#[path = "linear/tuples.rs"]
mod tuples;
#[path = "linear/utf8.rs"]
mod utf8;
#[path = "linear/vector.rs"]
mod vector;
#[path = "linear/views.rs"]
mod views;
#[path = "linear/writebacks.rs"]
mod writebacks;

fn args() -> [BV; 3] {
    ["a", "b", "index"].map(|name| BV::new_const(name, 64))
}
fn valid(values: &[BV]) -> Bool {
    Bool::and(
        &values
            .iter()
            .map(|x| x.extract(31, 0).eq(u32v(4)))
            .collect::<Vec<_>>(),
    )
}
fn kernel(output: &str, body: &str) -> Vec<u8> {
    compile("a:u32,b:u32,n:u32", output, body)
}
fn expect(label: &str, body: &str, returns: &str, expected: BV, extra_trap: Bool) {
    let xs = args();
    let trap = Bool::or(&[valid(&xs).not(), extra_trap]);
    prove(
        label,
        &kernel(returns, body),
        &xs,
        Outcome {
            word: expected,
            trap,
        },
    );
}

#[test]
fn empty_oversize_and_checked_prefixes_have_distinct_outcomes() {
    let [a, b, n] = args();
    let end = n.extract(63, 32);
    let choose = |at, yes: &BV, no: &BV| end.eq(u32v(at)).ite(yes, no);
    let none = word(2);
    expect(
        "last of a checked prefix",
        "let row=[a,b];row.get(..n as usize).and_then(|v| v.last().copied())",
        "Option<u32>",
        choose(1, &a, &choose(2, &b, &none)),
        Bool::from_bool(false),
    );
    expect(
        "first following checked split with early exit",
        "let row=[a,b];let (_,right)=row.split_at_checked(n as usize)?;right.first().copied()",
        "Option<u32>",
        choose(0, &a, &choose(1, &b, &none)),
        Bool::from_bool(false),
    );
    expect(
        "first sliding window",
        "let row=[a,b];row.windows(n as usize).next().map(|part|part[0])",
        "Option<u32>",
        end.bvule(u32v(2)).ite(&a, &none),
        end.eq(u32v(0)),
    );
    expect(
        "first of last fixed chunk",
        "let row=[a,b];let input=&row[..n as usize];input.last_chunk::<1>().map(|x|x[0])",
        "Option<u32>",
        choose(1, &a, &choose(2, &b, &none)),
        end.bvugt(u32v(2)),
    );
}

#[test]
fn disjoint_views_and_indexed_updates_preserve_the_old_snapshot() {
    let [a, b, n] = args();
    let offset = n.extract(63, 32);
    let inside = offset.bvult(u32v(2));
    let first = offset.eq(u32v(0));
    expect(
        "write indexed subrange",
        "let mut row=[a,b];let r=&mut row[..2];r[n as usize]=7;row[0]",
        "u32",
        first.ite(&word((7 << 32) | 4), &a),
        inside.not(),
    );
    expect(
        "copy across disjoint mutable halves",
        "let mut row=[a,b];let (x,y)=row.split_at_mut(1);x[0]=y[0];y[0]=n;row[0]",
        "u32",
        b.clone(),
        Bool::from_bool(false),
    );
    expect(
        "snapshot before an update",
        "let mut row=[a,b];let old=row;let v=&mut row[..];v[1]=n;old[1]",
        "u32",
        b.clone(),
        Bool::from_bool(false),
    );
    // Split only on the three valid encodings of n. Both array elements
    // are still arbitrary Wasm words in every case, including malformed
    // tags. Every other 64-bit n must trap before producing an answer.
    let bytes = kernel(
        "u32",
        "let mut row=[a,b];row[..n as usize].reverse();row[0]",
    );
    let lengths = [word(4), word((1 << 32) | 4), word((2 << 32) | 4)];
    let other = Bool::and(&lengths.iter().map(|v| n.ne(v)).collect::<Vec<_>>());
    for (i, x) in lengths.into_iter().enumerate() {
        let xs = [a.clone(), b.clone(), x];
        prove(
            &format!("reverse length {i}"),
            &bytes,
            &xs,
            Outcome {
                word: if i == 2 { b.clone() } else { a.clone() },
                trap: valid(&xs).not(),
            },
        );
    }
    let observed = Module::parse(&bytes).run("run", &args());
    unsat(
        "all malformed or oversized prefix lengths trap",
        Bool::and(&[other, observed.trap.not()]),
    );
}

#[test]
fn typed_bytes_use_unsigned_positions_and_exact_ascii_intervals() {
    let [a, b, n] = args();
    let index = n.extract(63, 32);
    let x = index.eq(u32v(0)).ite(&a, &b).extract(39, 32).zero_ext(24);
    for (method, start, change) in [
        ("lowercase", 65u32, x.bvadd(u32v(32))),
        ("uppercase", 97u32, x.bvsub(u32v(32))),
    ] {
        let letter = x.bvsub(u32v(start)).bvult(u32v(26));
        let value = letter.ite(&change, &x).concat(u32v(4));
        expect(
            method,
            &format!(
                "let mut data=[a as u8,b as u8];data.make_ascii_{method}();data[n as usize] as u32"
            ),
            "u32",
            value,
            index.bvuge(u32v(2)),
        );
    }
}

#[test]
fn a_four_byte_stride_in_a_word_view_changes_the_second_element() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = kernel("u32", "let row=[a,b];let part=&row[..];part[n as usize]");
    let mut sites = vec![];
    for section in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = section.unwrap() {
            let mut prior = None;
            for step in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (op, i) = step.unwrap();
                if matches!(op, Operator::I64Shl) {
                    if let Some(offset) = prior {
                        sites.push(offset);
                    }
                }
                prior = matches!(op, Operator::I64Const { value: 3 }).then_some(i + 1);
            }
        }
    }
    assert!(!sites.is_empty());
    for offset in sites {
        assert_eq!(bytes[offset], 3);
        bytes[offset] = 2;
    }
    let [a, b, _] = args();
    let inputs = [a, b.clone(), word((1 << 32) | 4)];
    let actual = Module::parse(&bytes).run("run", &inputs);
    let fault = inequivalence(
        actual,
        Outcome {
            word: b,
            trap: valid(&inputs).not(),
        },
    );
    assert_eq!(
        solver_for(Bool::and(&[valid(&inputs), fault])).check(),
        SatResult::Sat
    );
}

#[test]
fn endpoint_selection_exchanges_the_first_maximum_after_two_comparisons() {
    let [a, b, n] = args();
    // Observing the old first position distinguishes equal maxima:
    // when a == b > n the exchange must replace a, leaving b alone.
    let first = Bool::and(&[a.bvuge(&b), a.bvuge(&n)]).ite(&n, &a);
    expect(
        "first maximum including ties and comparator count",
        r#"
        let mut values=[a,b,n];
        let mut calls=0u32;
        let (_,_,_)=values.select_nth_unstable_by(2,|x,y|{calls+=1;x.cmp(y)});
        assert!(calls==2);
        values[0]
        "#,
        "u32",
        first,
        Bool::from_bool(false),
    );
}

#[test]
fn three_value_rank_is_the_unique_middle_order_statistic() {
    let [a, b, n] = args();
    let maximum = |x: &BV, y: &BV| x.bvugt(y).ite(x, y);
    let minimum = |x: &BV, y: &BV| x.bvult(y).ite(x, y);
    let middle = maximum(&minimum(&a, &b), &minimum(&maximum(&a, &b), &n));
    for (method, expected) in [
        ("select_nth_unstable(1)", middle.clone()),
        ("select_nth_unstable_by(1,|x,y|y.cmp(x))", middle),
        (
            "select_nth_unstable_by_key(2,|v|*v)",
            maximum(&maximum(&a, &b), &n),
        ),
    ] {
        expect(
            method,
            &format!("let mut values=[a,b,n];let row=&mut values[..];*row.{method}.1"),
            "u32",
            expected,
            Bool::from_bool(false),
        );
    }
    let low = minimum(&a, &b);
    for (label, expr, left, right) in [
        (
            "rank and bounds on a pair",
            "*row.select_nth_unstable(n as usize).1",
            low.clone(),
            maximum(&a, &b),
        ),
        (
            "writing the pivot updates the owner",
            "let (_,x,_)=row.select_nth_unstable(n as usize);*x=9;values[0]",
            word((9 << 32) | 4),
            low,
        ),
    ] {
        let bytes = kernel(
            "u32",
            &format!("let mut values=[b,a];let row=&mut values[..];{expr}"),
        );
        let mut cases = vec![];
        for (k, expected) in [left, right].into_iter().enumerate() {
            let position = word(((k as u64) << 32) | 4);
            cases.push(n.eq(&position));
            let xs = [a.clone(), b.clone(), position];
            prove(
                &format!("{label}, rank {k}"),
                &bytes,
                &xs,
                Outcome {
                    word: expected,
                    trap: valid(&xs).not(),
                },
            );
        }
        prove_other_indices_trap(label, &bytes, cases);
    }
}

// In each finite case, specialize only the index words. The complement
// includes every malformed encoding and every invalid index combination.
fn prove_other_indices_trap(label: &str, bytes: &[u8], cases: Vec<Bool>) {
    let actual = Module::parse(bytes).run("run", &args());
    unsat(
        &format!("{label}, rejected indices"),
        Bool::and(&[Bool::or(&cases).not(), actual.trap.not()]),
    );
}

#[test]
fn checked_mutable_access_has_a_first_error_and_precise_footprint() {
    let [first, second, last] = args().map(|x| x.extract(63, 32));
    let inside = |x: &BV| x.bvult(u32v(3));
    let same = first.eq(&second);
    let overlap = Bool::or(&[last.eq(&first), last.eq(&second)]);
    let bounds = word((1 << 32) | 4);
    let duplicate = word((2 << 32) | 4);
    let next = inside(&last).ite(&overlap.ite(&duplicate, &word(4)), &bounds);
    let result =
        Bool::and(&[inside(&first), inside(&second)]).ite(&same.ite(&duplicate, &next), &bounds);
    expect(
        "index validation order",
        "let mut row=[1u32,2,3];match row.get_disjoint_mut([a as usize,b as usize,n as usize]){
            Ok(_)=>0u32,
            Err(core::slice::GetDisjointMutError::IndexOutOfBounds)=>1,
            Err(core::slice::GetDisjointMutError::OverlappingIndices)=>2
        }",
        "u32",
        result,
        Bool::from_bool(false),
    );
    let bytes=kernel("u32",
        "let mut row=[5u32,n,7];let [x,y]=row.get_disjoint_mut([a as usize,b as usize]).unwrap();*x=9;*y=8;row[1]");
    let [a, b, raw] = args();
    let n = raw.extract(63, 32).concat(u32v(4));
    // Valid payloads remain symbolic. The complementary trap query also
    // covers every untagged third argument for the six valid index pairs.
    let mut cases = vec![];
    for i in 0..3u64 {
        for j in 0..3u64 {
            if i == j {
                continue;
            }
            let xs = [word((i << 32) | 4), word((j << 32) | 4), n.clone()];
            cases.push(Bool::and(&[a.eq(&xs[0]), b.eq(&xs[1]), raw.eq(&n)]));
            let mut expected = [word((5 << 32) | 4), n.clone(), word((7 << 32) | 4)];
            expected[i as usize] = word((9 << 32) | 4);
            expected[j as usize] = word((8 << 32) | 4);
            prove(
                &format!("independent updates at {i} and {j}"),
                &bytes,
                &xs,
                Outcome {
                    word: expected[1].clone(),
                    trap: valid(&xs).not(),
                },
            );
        }
    }
    prove_other_indices_trap("disjoint access", &bytes, cases);
    for (range, ok) in [
        (
            "a as usize..b as usize,n as usize..3",
            Bool::and(&[
                first.bvule(&second),
                second.bvule(u32v(3)),
                last.bvule(u32v(3)),
                Bool::or(&[second.bvule(&last), first.eq(u32v(3))]),
            ]),
        ),
        (
            "a as usize..=b as usize,n as usize..=2",
            Bool::and(&[
                first.bvule(&second),
                second.bvult(&last),
                last.bvule(u32v(2)),
            ]),
        ),
    ] {
        expect(
            range,
            &format!("let mut v=[1u32;3];v.get_disjoint_mut([{range}]).is_ok()"),
            "bool",
            flag(ok, 64),
            Bool::from_bool(false),
        );
    }
}

#[test]
fn predicate_scans_exclude_the_separator_and_do_not_skip_empty_fields() {
    let [a, b, n] = args();
    let first = a.eq(&n);
    let second = b.eq(&n);
    let empty = word(4);
    let one = word((1 << 32) | 4);
    let two = word((2 << 32) | 4);
    for (op, expected) in [
        ("split", first.ite(&empty, &second.ite(&one, &two))),
        ("rsplit", second.ite(&empty, &first.ite(&one, &two))),
        ("split_inclusive", first.ite(&one, &two)),
    ] {
        expect(
            op,
            &format!("let v=[a,b];v.{op}(|x|*x==n).next().unwrap().len() as u32"),
            "u32",
            expected,
            Bool::from_bool(false),
        );
    }
    let length =
        Bool::and(&[a.eq(&b), b.eq(&n)]).ite(&word((3 << 32) | 4), &a.eq(&b).ite(&two, &one));
    expect(
        "first equal run",
        "let v=[a,b,n];v.chunk_by(|x,y|x==y).next().unwrap().len() as u32",
        "u32",
        length,
        Bool::from_bool(false),
    );
}

#[test]
fn detached_ends_leave_exactly_the_unclaimed_interval() {
    let [a, b, n] = args();
    let k = n.extract(63, 32);
    let inside = k.bvule(u32v(2));
    let unchanged = k.bvugt(u32v(2));
    let none = word(2);
    let empty = word(4);
    let one = word((1 << 32) | 4);
    let two = word((2 << 32) | 4);
    let sub = |x: &BV| x.extract(63, 32).bvsub(&k).concat(u32v(4));
    for (label, source, ty, expected) in [
        (
            "prefix length or None",
            "v.split_off(..n as usize).map(|p|p.len() as u32)",
            "Option<u32>",
            inside.ite(&n, &none),
        ),
        (
            "tail after a prefix",
            "let _=v.split_off(..n as usize);v.len() as u32",
            "u32",
            unchanged.ite(&two, &sub(&two)),
        ),
        (
            "tail after inclusive prefix",
            "let _=v.split_off(..=n as usize);v.len() as u32",
            "u32",
            k.bvult(u32v(2)).ite(&sub(&one), &two),
        ),
        (
            "last before suffix",
            "let _=v.split_off(n as usize..);v.split_off_last().copied()",
            "Option<u32>",
            n.eq(&empty).ite(&none, &n.eq(&one).ite(&a, &b)),
        ),
        (
            "first after prefix",
            "let _=v.split_off(..n as usize);v.split_off_first().copied()",
            "Option<u32>",
            n.eq(&two).ite(&none, &n.eq(&one).ite(&b, &a)),
        ),
    ] {
        expect(
            label,
            &format!("let data=[a,b];let mut v=data.as_slice();{source}"),
            ty,
            expected,
            Bool::from_bool(false),
        );
    }
    let setup="let mut data=[1u32,a,b,2];let mut v=&mut data[1..3];let x=v.split_off_first_mut().unwrap();let y=v.split_off_last_mut().unwrap();*y=*x;*x=n;";
    // Compare all four positions, including both neighbors of the view.
    for (j, expected) in [one, n, a, two].into_iter().enumerate() {
        expect(
            &format!("two detached writes, owner slot {j}"),
            &format!("{setup}data[{j}]"),
            "u32",
            expected,
            Bool::from_bool(false),
        );
    }
}

#[test]
fn initialized_memory_and_relative_positions_have_no_hidden_base_address() {
    let [a, b, n] = args();
    let at = n.extract(63, 32);
    let inside = at.bvult(u32v(2));
    expect(
        "replace an initialized scalar",
        "let mut x=core::mem::MaybeUninit::new(a);*x.write(b)",
        "u32",
        b.clone(),
        Bool::from_bool(false),
    );
    for op in ["write_copy_of_slice", "write_clone_of_slice"] {
        expect(op,&format!(
            "let mut buf=[core::mem::MaybeUninit::uninit();2];let v=buf.{op}(&[a,b]);v.reverse();v[n as usize]"
        ),"u32",at.eq(u32v(0)).ite(&b,&a),inside.not());
    }
    expect(
        "reference identity despite identical contents",
        "let data=[a,a];let row=&data[..];let x=&row[n as usize];row[1..].element_offset(x).map(|j|j as u32)",
        "Option<u32>",
        at.eq(u32v(1)).ite(&word(4), &word(2)),
        inside.not(),
    );
    let index = at.bvand(u32v(0x3fff_ffff));
    expect(
        "wrapping word position in an exclusive-end interval",
        "let data=[a,b];let row=&data[..];let p=row.as_ptr().wrapping_add(n as usize);row.as_ptr_range().contains(&p)",
        "bool",
        flag(index.bvult(u32v(2)), 64),
        Bool::from_bool(false),
    );
    expect("a mutable interval ends at the same address after a write",
        "let mut data=[a,b];let row=&mut data[..];let p=row.as_mut_ptr_range();row[1]=n;row.as_ptr_range().end==p.end.cast_const()",
        "bool",flag(Bool::from_bool(true),64),Bool::from_bool(false));
}

#[test]
fn utf8_two_bytes_and_ascii_escapes_follow_the_byte_tables() {
    let [a, b, _] = args().map(|x| x.extract(39, 32).zero_ext(24));
    let tagged = |v: BV| v.concat(u32v(4));
    let byte = |n| tagged(u32v(n));
    let interval = |v: &BV, lo, hi| Bool::and(&[v.bvuge(u32v(lo)), v.bvule(u32v(hi))]);
    let ascii = a.bvult(u32v(128));
    let trail = interval(&b, 0x80, 0xbf);
    let valid_pair = Bool::and(&[interval(&a, 0xc2, 0xdf), trail.clone()]);
    let valid = ascii.ite(
        &b.bvult(u32v(128)).ite(&byte(2), &byte(1)),
        &valid_pair.ite(&byte(2), &byte(0)),
    );
    let truncated = Bool::or(&[
        Bool::and(&[a.eq(u32v(0xe0)), interval(&b, 0xa0, 0xbf)]),
        Bool::and(&[interval(&a, 0xe1, 0xec), trail.clone()]),
        Bool::and(&[a.eq(u32v(0xed)), interval(&b, 0x80, 0x9f)]),
        Bool::and(&[interval(&a, 0xee, 0xef), trail.clone()]),
        Bool::and(&[a.eq(u32v(0xf0)), interval(&b, 0x90, 0xbf)]),
        Bool::and(&[interval(&a, 0xf1, 0xf3), trail]),
        Bool::and(&[a.eq(u32v(0xf4)), interval(&b, 0x80, 0x8f)]),
    ]);
    let invalid = valid
        .eq(byte(2))
        .ite(&byte(0), &truncated.ite(&byte(2), &byte(1)));
    for (field, expected) in [("valid", valid), ("invalid", invalid)] {
        expect(&format!("two-byte UTF-8 {field} prefix"),
            &format!("let row=[a as u8,b as u8];row.utf8_chunks().next().unwrap().{field}().len() as u32"),
            "u32",expected,Bool::from_bool(false));
    }
    let escapes = Bool::or(&[9, 10, 13, 34, 39, 92].map(|i| a.eq(u32v(i))));
    let plain = interval(&a, 32, 126);
    let width = escapes.ite(&byte(2), &plain.ite(&byte(1), &byte(4)));
    let first = Bool::and(&[plain, escapes.not()]).ite(&tagged(a), &byte(92));
    expect(
        "escaped slice width",
        "[a as u8].escape_ascii().count() as u32",
        "u32",
        width,
        Bool::from_bool(false),
    );
    expect(
        "escaped slice first byte",
        "[a as u8].escape_ascii().next().unwrap() as u32",
        "u32",
        first,
        Bool::from_bool(false),
    );
}

#[test]
fn private_word_encoding_and_decoding_preserve_byte_order_and_sign() {
    let [a, b, n] = args();
    let index = n.extract(63, 32);
    // Independent bytes, with no relationship between high and low halves.
    let bytes = [
        a.extract(39, 32),
        b.extract(39, 32),
        a.extract(47, 40),
        b.extract(47, 40),
    ];
    let inputs = ["a as u8", "b as u8", "(a>>8) as u8", "(b>>8) as u8"];
    for (width, count) in [(8u32, 1usize), (16, 2), (32, 4)] {
        for (prefix, signed) in [("i", true), ("u", false)] {
            let ty = format!("{prefix}{width}");
            for order in ["le", "be"] {
                let offset = |i: usize| if order == "le" { i } else { count - 1 - i };
                let mut expected = bytes[offset(0)].clone();
                let mut selected = u32v(0);
                for i in 0..count {
                    if i > 0 {
                        expected = bytes[offset(i)].concat(&expected);
                    }
                    let shift = 32 + offset(i) as u32 * 8;
                    let byte = a.extract(shift + 7, shift).zero_ext(24);
                    selected = index.eq(u32v(i as u32)).ite(&byte, &selected);
                }
                let payload = if signed {
                    expected.sign_ext(32 - width)
                } else {
                    expected.zero_ext(32 - width)
                };
                let input = inputs[..count].join(",");
                expect(
                    &format!("private {ty} from_{order}_bytes"),
                    &format!("{ty}::from_{order}_bytes([{input}]) as u32"),
                    "u32",
                    payload.concat(u32v(4)),
                    Bool::from_bool(false),
                );
                expect(
                    &format!("private {ty} to_{order}_bytes at arbitrary index"),
                    &format!("let bytes=(a as {ty}).to_{order}_bytes();bytes[n as usize] as u32"),
                    "u32",
                    selected.concat(u32v(4)),
                    index.bvuge(u32v(count as u32)),
                );
            }
        }
    }
}

#[test]
fn scalar_validation_and_unit_lengths_cover_the_entire_word_space() {
    let [x, base, _] = args().map(|x| x.extract(63, 32));
    let tagged = |v: BV| v.concat(u32v(4));
    let value = |n| tagged(u32v(n));
    let ok = Bool::or(&[
        x.bvult(u32v(0xd800)),
        Bool::and(&[x.bvuge(u32v(0xe000)), x.bvule(u32v(0x10ffff))]),
    ]);
    expect(
        "scalar or void",
        "char::from_u32(a).map(|c| c as u32)",
        "Option<u32>",
        ok.ite(&tagged(x.clone()), &word(2)),
        Bool::from_bool(false),
    );
    let units = |threshold| x.bvuge(u32v(threshold)).ite(&u32v(1), &u32v(0));
    expect(
        "UTF-8 width and rejection of surrogate code points",
        "char::from_u32(a).unwrap().len_utf8() as u32",
        "u32",
        tagged(
            u32v(1)
                .bvadd(units(128))
                .bvadd(units(2048))
                .bvadd(units(65536)),
        ),
        ok.not(),
    );
    expect(
        "UTF-16 code unit count",
        "char::from_u32(a).unwrap().len_utf16() as u32",
        "u32",
        tagged(u32v(1).bvadd(units(65536))),
        ok.not(),
    );
    let digit = x.bvult(u32v(10)).ite(&u32v(48), &u32v(87)).bvadd(&x);
    expect(
        "from_digit accepts zero and unary radices",
        "char::from_digit(a,b).map(|c|c as u32)",
        "Option<u32>",
        x.bvult(&base).ite(&tagged(digit), &word(2)),
        base.bvugt(u32v(36)),
    );
    let decimal = x.bvsub(u32v(48));
    let alpha = x.bvor(u32v(32)).bvsub(u32v(97));
    let decoded = decimal.bvult(u32v(10)).ite(
        &decimal,
        &alpha.bvult(u32v(26)).ite(&alpha.bvadd(u32v(10)), &u32v(36)),
    );
    expect(
        "ASCII digits reject non-ASCII inputs and invalid radices",
        "char::from_u32(a).unwrap_or('?').to_digit(b).unwrap_or(36)",
        "u32",
        decoded.bvult(&base).ite(&tagged(decoded), &value(36)),
        Bool::or(&[base.bvult(u32v(2)), base.bvugt(u32v(36))]),
    );
}

// Expand select(store(...), address) into the corresponding equality
// and conditional byte. The memory address can depend on the scalar width
// or on a preceding parse. Keep every branch and every malformed tag.
fn expect_memory(label: &str, body: &str, ret: &str, expected: BV, extra_trap: Bool) {
    let xs = args();
    let outcome = Module::parse(&kernel(ret, body)).run("run", &xs);
    let reference = Outcome {
        word: expected,
        trap: Bool::or(&[valid(&xs).not(), extra_trap]),
    };
    let goal = z3::Goal::new(false, false, false);
    goal.assert(&inequivalence(outcome, reference));
    let mut params = Params::new();
    params.set_bool("blast_select_store", true);
    let result = z3::Tactic::new("simplify")
        .apply(&goal, Some(&params))
        .unwrap();
    let mut all = result.list_subgoals();
    let simplified = all.next().unwrap();
    assert!(all.next().is_none());
    unsat(label, Bool::and(&simplified.get_formulas()));
}

#[test]
fn scalar_encoding_preserves_the_suffix_and_both_surrogate_halves() {
    let [x, b, _] = args().map(|v| v.extract(63, 32));
    let below = x.bvult(u32v(0x10000));
    let trap = Bool::or(&[
        Bool::and(&[x.bvuge(u32v(0xd800)), x.bvule(u32v(0xdfff))]),
        x.bvugt(u32v(0x10ffff)),
    ]);
    let first = x.extract(20, 10).zero_ext(21).bvadd(u32v(0xd7c0));
    let second = x.extract(9, 0).zero_ext(22).bvadd(u32v(0xdc00));
    let pair = below
        .ite(&x, &first)
        .extract(15, 0)
        .concat(below.ite(&b, &second).extract(15, 0))
        .concat(u32v(4));
    expect_memory("UTF-16 high and low surrogate words, or the original sentinel",
        "let mut w=[b as u16;2];char::from_u32(a).unwrap().encode_utf16(&mut w);((w[0] as u32)<<16) | w[1] as u32",
        "u32",pair,trap);
}

#[test]
fn two_byte_str_validator_and_decoder_agree_with_the_scalar_equations() {
    let [a, b, _] = args().map(|v| v.extract(39, 32).zero_ext(24));
    let ascii = Bool::and(&[a.bvult(u32v(128)), b.bvult(u32v(128))]);
    let pair = Bool::and(&[
        a.bvuge(u32v(194)),
        a.bvult(u32v(224)),
        b.bvuge(u32v(128)),
        b.bvult(u32v(192)),
    ]);
    let valid = Bool::or(&[ascii.clone(), pair.clone()]);
    let merged = a.extract(4, 0).concat(b.extract(5, 0)).zero_ext(21);
    let none = word(2);
    expect_memory(
        "valid two-byte str or failure",
        "str::from_utf8(&[a as u8,b as u8]).is_ok()",
        "bool",
        flag(valid.clone(), 64),
        Bool::from_bool(false),
    );
    expect_memory(
        "first scalar of a validated two-byte str",
        "let row=[a as u8,b as u8];str::from_utf8(&row).ok()?.chars().next().map(|c|c as u32)",
        "Option<u32>",
        valid.ite(&ascii.ite(&a, &merged).concat(u32v(4)), &none),
        Bool::from_bool(false),
    );
    expect_memory(
        "boundary at byte one of a validated str",
        "let row=[a as u8,b as u8];str::from_utf8(&row).unwrap().is_char_boundary(1)",
        "bool",
        flag(ascii, 64),
        valid.not(),
    );
}

#[test]
fn four_byte_utf8_accepts_exactly_the_scalar_partitions() {
    // Enumerate the eight partitions of four bytes into complete scalars.
    // This oracle has no cursor or continuation state shared with the scan.
    let [raw, _, _] = args();
    let [a, b, c, d] = [56, 48, 40, 32].map(|i| raw.extract(i + 7, i).zero_ext(24));
    let in_range = |x: &BV, lo, hi| Bool::and(&[x.bvuge(u32v(lo)), x.bvule(u32v(hi))]);
    let ascii = |x: &BV| x.bvult(u32v(128));
    let trail = |x: &BV| in_range(x, 0x80, 0xbf);
    let pair = |x: &BV, y: &BV| Bool::and(&[in_range(x, 0xc2, 0xdf), trail(y)]);
    let triple = |x: &BV, y: &BV, z: &BV| {
        let prefix = Bool::or(&[
            Bool::and(&[x.eq(u32v(0xe0)), in_range(y, 0xa0, 0xbf)]),
            Bool::and(&[in_range(x, 0xe1, 0xec), trail(y)]),
            Bool::and(&[x.eq(u32v(0xed)), in_range(y, 0x80, 0x9f)]),
            Bool::and(&[in_range(x, 0xee, 0xef), trail(y)]),
        ]);
        Bool::and(&[prefix, trail(z)])
    };
    let wide = Bool::or(&[
        Bool::and(&[a.eq(u32v(0xf0)), in_range(&b, 0x90, 0xbf)]),
        Bool::and(&[in_range(&a, 0xf1, 0xf3), trail(&b)]),
        Bool::and(&[a.eq(u32v(0xf4)), in_range(&b, 0x80, 0x8f)]),
    ]);
    let valid = Bool::or(&[
        Bool::and(&[ascii(&a), ascii(&b), ascii(&c), ascii(&d)]),
        Bool::and(&[pair(&a, &b), ascii(&c), ascii(&d)]),
        Bool::and(&[ascii(&a), pair(&b, &c), ascii(&d)]),
        Bool::and(&[ascii(&a), ascii(&b), pair(&c, &d)]),
        Bool::and(&[pair(&a, &b), pair(&c, &d)]),
        Bool::and(&[triple(&a, &b, &c), ascii(&d)]),
        Bool::and(&[ascii(&a), triple(&b, &c, &d)]),
        Bool::and(&[wide, trail(&c), trail(&d)]),
    ]);
    expect_memory(
        "four arbitrary bytes form complete UTF-8 scalars",
        "let bytes=a.to_be_bytes();str::from_utf8(&bytes).is_ok()",
        "bool",
        flag(valid, 64),
        Bool::from_bool(false),
    );
}

#[test]
fn field_seeks_distinguish_trailing_empty_fields_and_match_offsets() {
    let xs = args();
    let i = xs[2].extract(63, 32);
    let tag = |n| u32v(n).concat(u32v(4));
    let split = r#""//".split('/').nth(n as usize).map(|s|s.len() as u32).unwrap_or(5)"#;
    let answer = i.bvule(u32v(2)).ite(&tag(0), &tag(5));
    expect_memory(
        "a trailing empty split field at the last possible index",
        split,
        "u32",
        answer.clone(),
        Bool::from_bool(false),
    );
    expect_memory(
        "non-overlapping matches return byte offsets for all indices",
        r#""....".match_indices("..").nth(n as usize).map(|(j,_)|j as u32).unwrap_or(5)"#,
        "u32",
        i.eq(u32v(0))
            .ite(&tag(0), &i.eq(u32v(1)).ite(&tag(2), &tag(5))),
        Bool::from_bool(false),
    );
    // The otherwise identical terminator iterator drops exactly index 2.
    let mutant = kernel("u32", &split.replace(".split(", ".split_terminator("));
    let observed = Module::parse(&mutant).run("run", &xs);
    let solver = solver_for(Bool::and(&[
        valid(&xs),
        observed.trap.not(),
        observed.word.ne(answer),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    assert_eq!(
        solver.get_model().unwrap().eval(&i, true).unwrap().as_u64(),
        Some(2)
    );
    println!("SAT field terminator mutation distinguished at index 2");
}

#[test]
fn array_tallies_cover_all_relations_with_signed_and_unsigned_thresholds() {
    let [a, b, t] = args();
    let x = a.extract(63, 32);
    let y = b.extract(63, 32);
    let z = t.extract(63, 32);
    // Include a duplicate and a value equal to the threshold. Unsupported
    // fallback paths would have a host import and fail this closed proof.
    for (op, ty, f) in [
        (
            "<",
            "u32",
            (|a: &BV, b: &BV| a.bvult(b)) as fn(&BV, &BV) -> Bool,
        ),
        (">", "u32", |a: &BV, b: &BV| a.bvugt(b)),
        ("==", "u32", |a: &BV, b: &BV| a.eq(b)),
        ("!=", "u32", |a: &BV, b: &BV| a.ne(b)),
        ("<=", "i32", |a: &BV, b: &BV| a.bvsle(b)),
        (">=", "i32", |a: &BV, b: &BV| a.bvsge(b)),
        ("<", "i32", |a: &BV, b: &BV| a.bvslt(b)),
        (">", "i32", |a: &BV, b: &BV| a.bvsgt(b)),
    ] {
        let body = format!(
            r#"
            let key=n as {ty};
            let row=[a as {ty},b as {ty},key,a as {ty}];
            row.iter().filter(|&&v| v {op} key).count() as u32"#
        );
        let value = [&x, &y, &z, &x]
            .into_iter()
            .fold(u32v(0), |count, v| count.bvadd(flag(f(v, &z), 32)));
        expect(
            &format!("array count {ty} {op}"),
            &body,
            "u32",
            value.concat(u32v(4)),
            Bool::from_bool(false),
        );
    }
}

// An arbitrary ledger read keeps this method on real SDK handles. Check
// the complete exchange independently of the private-array lowering.
#[test]
fn a_tally_in_a_host_method_reads_the_unpacked_words_before_the_ledger() {
    use ledger::mismatch;
    use wasm::Reply;
    let bytes = kernel(
        "u32",
        r#"
        let row=[a,b];
        let total=row.iter().filter(|&&v|v<n).count() as u32;
        total.wrapping_add(env::get_ledger_sequence())
    "#,
    );
    let mut module = Module::with_imports(&bytes, &[("v", "h", 3), ("x", "3", 0), ("v", "g", 2)]);
    let xs = args();
    let key = xs[2].extract(63, 32);
    let handle = BV::new_const("tally_handle", 32).concat(u32v(75));
    let seq = BV::new_const("tally_ledger", 32);
    let [pack, unpack, read] =
        ["pack", "unpack", "read"].map(|s| Bool::new_const(format!("tally_{s}_failed")));
    // Supply arbitrary valid returned words. The equation therefore
    // also checks the loads when the scratch contents have changed.
    let pair = ["left", "right"].map(|s| BV::new_const(format!("tally_{s}"), 32));
    module.vector_pair(1, pair.each_ref().map(|x| x.concat(u32v(4))));
    let (actual, trace) = module.scripted(
        "run",
        &xs,
        &[
            Reply {
                import: 2,
                word: handle.clone(),
                trap: pack.clone(),
            },
            Reply {
                import: 0,
                word: word(2),
                trap: unpack.clone(),
            },
            Reply {
                import: 1,
                word: seq.concat(u32v(4)),
                trap: read.clone(),
            },
        ],
    );
    let inputs = valid(&xs);
    let packed = Bool::and(&[inputs.clone(), pack.not()]);
    let loaded = Bool::and(&[packed.clone(), unpack.not()]);
    let count = pair
        .iter()
        .fold(seq, |n, v| n.bvadd(flag(v.bvult(&key), 32)));
    let len = word((2 << 32) | 4);
    unsat(
        "tally using SDK vector and ledger sequence",
        Bool::or(&[
            mismatch(&trace[0], &inputs, &[word(4), len.clone()]),
            Bool::and(&[
                inputs,
                Bool::or(&[
                    trace[0].word_at(0).ne(&xs[0]),
                    trace[0].word_at(8).ne(&xs[1]),
                ]),
            ]),
            mismatch(&trace[1], &packed, &[handle, word(4), len]),
            mismatch(&trace[2], &loaded, &[]),
            inequivalence(
                actual,
                Outcome {
                    word: count.concat(u32v(4)),
                    trap: Bool::or(&[loaded.not(), read]),
                },
            ),
        ]),
    );
}

#[test]
fn unrolled_write_at_bound_one_still_rechecks_the_guard() {
    let [a, b, n] = args();
    let count = n.extract(63, 32);
    expect(
        "write at most once and recheck guard",
        "let mut row=[a,b]; #[bounded(1)] for i in 0..n {row[0]=row[1];} let s=&row[..1];s[0]",
        "u32",
        count.eq(u32v(0)).ite(&a, &b),
        count.bvugt(u32v(1)),
    );
    expect(
        "nested private writes expand only the outer loop",
        "let mut row=[a,b]; #[bounded(2)] for i in 0..n { #[bounded(2)] for j in 0..n { row[0]=row[1]; } } let s=&row[..1];s[0]",
        "u32",count.eq(u32v(0)).ite(&a,&b),count.bvugt(u32v(2)),
    );
}
