//! Exercise the actual private scratch copies with no SDK host oracle.
//! The expected rows use Rust's own insert/remove on symbolic values.
//! The index that observes the resulting row is independent of the edit.
use super::*;

fn edit(label: &str, body: &str, insert: bool, bytes: bool) {
    let wasm = compile("a:u32,x:u32,b:u32,n:u32,p:u32", "u32", body);
    let module = Module::parse(&wasm);
    let xs = ["a", "x", "b", "n", "p"].map(|name| BV::new_const(name, 64));
    let element = |value: &BV| {
        if bytes {
            // Rust's u32 -> u8 -> u32 conversion drops all but the low byte.
            value.extract(39, 32).zero_ext(24).concat(u32v(4))
        } else {
            value.clone()
        }
    };
    let p = xs[4].extract(63, 32);
    // Insertion in a pair and deletion from a triple both accept exactly
    // these three *words*. Each case also covers malformed other arguments.
    let indices = [word(4), word((1 << 32) | 4), word((2 << 32) | 4)];
    for (i, index) in indices.iter().enumerate() {
        let mut inputs = xs.clone();
        inputs[3] = index.clone();
        let mut row = vec![element(&xs[0]), element(&xs[2])];
        let (fallback, reading_removed) = if insert {
            row.insert(i, element(&xs[1]));
            (word(2), Bool::from_bool(false))
        } else {
            row.insert(1, element(&xs[1]));
            (row.remove(i), p.eq(u32v(u32::MAX)))
        };
        let result = row.iter().enumerate().fold(fallback, |other, (j, v)| {
            p.eq(u32v(j as u32)).ite(v, &other)
        });
        let bad_read = Bool::and(&[reading_removed.not(), p.bvuge(u32v(row.len() as u32))]);
        let expected = Outcome {
            word: result,
            trap: Bool::or(&[valid(&inputs).not(), bad_read]),
        };
        require_unsat(
            &format!("{label} at position {i}"),
            memory_solver_for(inequivalence(module.run("run", &inputs), expected)),
        );
    }
    // This complement includes legal payloads with the wrong tag, dirty
    // padding, oversized positions, and every other out-of-bounds index.
    let other = Bool::and(&indices.each_ref().map(|i| xs[3].ne(i)));
    let out = module.run("run", &xs);
    require_unsat(
        &format!("{label} rejects every other edit position"),
        memory_solver_for(Bool::and(&[other, out.trap.not()])),
    );
}

#[test]
fn insertion_allows_the_end_and_preserves_both_sides() {
    edit(
        "Vec<u32> insert",
        "let mut v=alloc::vec::Vec::from([a,b]);v.insert(n as usize,x);v[p as usize]",
        true,
        false,
    );
    edit(
        "Vec<u8> insert",
        r#"let mut v=alloc::vec::Vec::from([a as u8,b as u8]);
            v.insert(n as usize,x as u8);
            v[p as usize] as u32"#,
        true,
        true,
    );
}

#[test]
fn deletion_reports_the_removed_element_and_compacts_the_suffix() {
    edit(
        "Vec<u32> remove",
        r#"let mut v=alloc::vec::Vec::from([a,x,b]);
            let item=v.remove(n as usize);
            if p==4294967295u32 {item} else {v[p as usize]}"#,
        false,
        false,
    );
    edit(
        "Vec<u8> remove",
        r#"let mut v=alloc::vec::Vec::from([a as u8,x as u8,b as u8]);
            let item=v.remove(n as usize);
            if p==4294967295u32 {item as u32} else {v[p as usize] as u32}"#,
        false,
        true,
    );
}

#[test]
fn pushing_and_popping_a_clone_preserves_the_original_and_the_prefix() {
    let wasm = kernel(
        "u32",
        r#"let source=alloc::vec::Vec::from([a,b]);
           let mut row=source.clone();
           row.push(n);
           assert!(source.len()==2);
           assert!(source[0]==a);
           assert!(source[1]==b);
           assert!(row.pop().unwrap()==n);
           assert!(row.len()==2);
           row[1]"#,
    );
    let xs = args();
    let expected = Outcome {
        word: xs[1].clone(),
        trap: valid(&xs).not(),
    };
    let original = Module::parse(&wasm).run("run", &xs);
    require_unsat(
        "push and pop preserve the snapshot",
        memory_solver_for(inequivalence(original, expected)),
    );

    // Drop the sole prefix copy, consuming the same operands. Demand a
    // distinguishing legal call and replay both artifacts independently.
    let mut changed = wasm.clone();
    views::mutate_one(
        &mut changed,
        |op| matches!(op, wasmparser::Operator::MemoryCopy { .. }),
        &[0xfc, 0x0a, 0, 0],
        &[0x1a, 0x1a, 0x1a, 0x01],
    );
    let wrong = Module::parse(&changed).run("run", &xs);
    let solver = memory_solver_for(Bool::and(&[
        valid(&xs),
        xs[1].ne(word(4)),
        Bool::or(&[wrong.trap.clone(), wrong.word.ne(&xs[1])]),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    assert_eq!(fixed::try_replay(&wasm, input).unwrap(), input[1]);
    let result = fixed::try_replay(&changed, input).ok();
    assert_ne!(result, Some(input[1]));
    let trap = model.eval(&wrong.trap, true).unwrap().as_bool().unwrap();
    assert_eq!(
        result,
        (!trap).then(|| model.eval(&wrong.word, true).unwrap().as_u64().unwrap() as i64)
    );
}

#[test]
fn append_empties_the_source_and_deque_pops_respect_both_ends() {
    let xs = args();
    for (label, body) in [
        (
            "linked list append",
            r#"let mut left=alloc::collections::LinkedList::from([a]);
               let mut right=alloc::collections::LinkedList::from([b,n]);
               let mut saved=right.clone();
               left.append(&mut right);
               assert!(right.is_empty());
               assert!(saved.pop_front().unwrap()==b);
               assert!(saved.pop_back().unwrap()==n);
               assert!(left.pop_front().unwrap()==a);
               assert!(left.pop_back().unwrap()==n);
               left.pop_back().unwrap()"#,
        ),
        (
            "deque push and pop at both ends",
            r#"let mut q=alloc::collections::VecDeque::from([b]);
               q.push_back(n);
               q.push_front(a);
               assert!(q.pop_front().unwrap()==a);
               assert!(q.pop_back().unwrap()==n);
               q.pop_front().unwrap()"#,
        ),
    ] {
        let out = Module::parse(&kernel("u32", body)).run("run", &xs);
        let expected = Outcome {
            word: xs[1].clone(),
            trap: valid(&xs).not(),
        };
        require_unsat(label, memory_solver_for(inequivalence(out, expected)));
    }
}

#[test]
fn two_word_max_heap_keeps_the_other_element_including_ties() {
    let wasm = kernel(
        "u32",
        r#"let heap=alloc::collections::BinaryHeap::from([a,b]);
           let row=heap.into_vec();
           row[n as usize]"#,
    );
    let xs = args();
    let [a, b, i] = xs.each_ref().map(|x| x.extract(63, 32));
    let max = a.bvuge(&b).ite(&a, &b);
    let min = a.bvuge(&b).ite(&b, &a);
    let expected = Outcome {
        word: i.eq(u32v(0)).ite(&max, &min).concat(u32v(4)),
        trap: Bool::or(&[valid(&xs).not(), i.bvuge(u32v(2))]),
    };
    let out = Module::parse(&wasm).run("run", &xs);
    require_unsat(
        "heapify pair",
        memory_solver_for(inequivalence(out, expected)),
    );
}
