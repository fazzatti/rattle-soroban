//! The emitted payload and the value returned by Event::data are built
//! independently. Check both paths, including each intermediate MapObject.
use super::*;
use crate::events::{guest, symbol, SOURCE};

fn put(t: &mut Trace, map: BV, key: &str, value: &BV, enabled: Bool) -> BV {
    let next = BV::new_const(format!("map_{}", t.replies.len()), 32).concat(u32v(76));
    let args = Arguments::Words(vec![map.clone(), symbol(key), value.clone()]);
    let written = t.request(&enabled, 3, args, next);
    enabled.ite(&written, &map)
}

fn publish(bytes: &[u8], sparse: bool) -> Claim {
    let args = ["id", "note", "value"].map(raw);
    let [id, note, value] = &args;
    let mut t = Trace::new();
    t.require(tag(id, 4));
    t.require(Bool::or(&[note.eq(word(2)), tag(note, 4)]));
    let (name, topic, constructor) = if sparse {
        let topic = t.allocate(0, Arguments::Symbol("default_map"), 74);
        ("automatic", topic, 1)
    } else {
        ("dense", symbol("dense_map"), 4)
    };
    let topics = t.vector(6, &[topic]);
    // The two constructors require all keys in the same sorted order.
    // The host drops Void entries only for the sparse import.
    let data = t.record(
        constructor,
        &[
            ("id", id.clone()),
            ("note", note.clone()),
            ("tag", value.clone()),
        ],
    );
    t.call(2, &[topics, data], word(2));

    // Event::data() uses declaration order. In the sparse case each
    // skipped write must leave the previous handle in place.
    // Check both addresses and the element count. Only the empty ranges
    // at zero are valid even when the VM starts with no linear memory.
    let empty = t.object(4, &[number(0), number(0), number(0)], 76);
    let always = Bool::from_bool(true);
    let output = if sparse {
        let first = put(&mut t, empty, "id", id, always);
        let second = put(&mut t, first, "note", note, note.ne(word(2)));
        put(&mut t, second, "tag", value, value.ne(word(2)))
    } else {
        let first = put(&mut t, empty, "tag", value, always.clone());
        let second = put(&mut t, first, "note", note, always.clone());
        put(&mut t, second, "id", id, always)
    };
    t.finish(&guest(bytes), name, &args, output)
}

#[test]
fn sparse_and_dense_publication_preserve_names_and_the_returned_map() {
    let bytes = artifact(SOURCE);
    for sparse in [true, false] {
        let claim = publish(&bytes, sparse);
        // Exercise all four field-presence combinations. False and a
        // tagged zero must both remain distinguishable from Void.
        for note in [word(2), number(0)] {
            for value in [word(2), word(0)] {
                let path = Bool::and(&[
                    claim.success.clone(),
                    claim.inputs[1].eq(&note),
                    claim.inputs[2].eq(value),
                ]);
                assert_eq!(solver_for(path).check(), SatResult::Sat);
            }
        }
        claim.prove(if sparse {
            "eventmaps.automatic"
        } else {
            "eventmaps.dense"
        });
    }
}

#[test]
fn topics_without_a_payload_publish_and_return_void() {
    let bytes = artifact(SOURCE);
    let mut t = Trace::new();
    let id = raw("id");
    t.require(tag(&id, 4));
    let topics = t.vector(6, &[symbol("heartbeat"), id.clone()]);
    t.call(2, &[topics, word(2)], word(2));
    t.finish(&guest(&bytes), "beat", &[id], word(2))
        .prove("eventmaps.beat");
}

#[test]
fn treating_false_as_absent_loses_the_last_sparse_write() {
    let original = artifact(SOURCE);
    let mut sites = Vec::new();
    for payload in Parser::new(0).parse_all(&original) {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for window in ops.windows(2) {
            if let [(Operator::I64Const { value: 2 }, pos), (Operator::I64Eq, _)] = window {
                sites.push(pos + 1);
            }
        }
    }
    // The two predicates now execute inline, in declaration order.
    // Keep the note check correct and change only the final tag test.
    let [note, tag]: [usize; 2] = sites.try_into().unwrap();
    assert_eq!((original[note], original[tag]), (2, 2));
    let mut changed = original.clone();
    changed[tag] = 0;
    let fault = publish(&changed, true);
    let conditions = Bool::and(&[
        fault.inputs[1].eq(number(0)),
        fault.inputs[2].eq(word(0)),
        fault.replies[6].word.ne(&fault.output),
    ]);
    let witness = fault.witness_where(conditions);
    let tag = witness.replay(&original, "automatic", 7);
    assert_eq!(tag.args[1], symbol("tag").as_u64().unwrap());
    assert_eq!(tag.args[2], 0);

    // The mutant must skip exactly that last put and return the map it
    // should have updated. Give Wasmi the same preceding seven replies.
    let (returned, note) = witness.observe(&changed, "automatic", 6, 7);
    assert_eq!(returned, tag.args[0]);
    assert_ne!(returned, witness.output);
    assert_eq!(note.args[1], symbol("note").as_u64().unwrap());
    assert_eq!(note.args[2], 4);
}

#[test]
fn swapping_two_values_only_in_the_published_dense_map_has_a_witness() {
    let original = artifact(SOURCE);
    let mut sites = Vec::new();
    for payload in Parser::new(0).parse_all(&original) {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        if !ops
            .iter()
            .any(|(op, _)| matches!(op, Operator::Call { function_index: 4 }))
        {
            continue;
        }
        // The constructor can be a separate helper or an inline frame.
        // Derive the slots from the actual value buffer supplied to import
        // 4 instead of assuming the helper's original argument numbers.
        let mut stores = Vec::new();
        for window in ops.windows(3) {
            match window {
                [(Operator::I32Const { value }, _), (Operator::LocalGet { local_index }, pos), (Operator::I64Store { memarg }, _)] =>
                {
                    stores.push((*value as u32 as u64 + memarg.offset, *local_index, pos + 1));
                }
                [(Operator::I64Const { value: base }, _), (Operator::I64Const { value: count }, _), (Operator::Call { function_index: 4 }, _)] =>
                {
                    if *count == 4 {
                        assert_eq!(*base, 4);
                        continue;
                    }
                    assert_eq!(*count, (3 << 32) | 4);
                    assert_eq!(*base as u32, 4);
                    for i in 0..3 {
                        let addr = (*base as u64 >> 32) + 8 * i;
                        let &(_, local, pos) = stores.iter().rev().find(|s| s.0 == addr).unwrap();
                        assert!(local < 128);
                        assert_eq!(original[pos], local as u8);
                        sites.push((local, pos));
                    }
                }
                _ => {}
            }
        }
    }
    assert_eq!(sites.len(), 3);
    assert!(sites[0].0 != sites[1].0 && sites[1].0 != sites[2].0 && sites[2].0 != sites[0].0);
    let mut changed = original.clone();
    changed.swap(sites[0].1, sites[1].1);
    let fault = publish(&changed, false);
    // Both exchanged words are well-formed U32Vals. A type check alone
    // cannot detect the difference.
    let conditions = Bool::and(&[tag(&fault.inputs[1], 4), fault.inputs[2].eq(word(0))]);
    let witness = fault.witness_where(conditions);
    let id = witness.inputs[0];
    let note = witness.inputs[1];
    assert_ne!(id, note);
    let values = |bytes: &[u8]| {
        let observed = witness.replay(bytes, "dense", 1);
        let at = (observed.args[1] >> 32) as usize;
        std::array::from_fn::<_, 3, _>(|i| {
            let start = at + i * 8;
            u64::from_le_bytes(observed.memory[start..start + 8].try_into().unwrap())
        })
    };
    assert_eq!(values(&original), [id, note, witness.inputs[2]]);
    assert_eq!(values(&changed), [note, id, witness.inputs[2]]);
}
