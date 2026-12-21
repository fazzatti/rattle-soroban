//! Keep the structural obligations independent from the parser. These
//! mutations simulate a change to the compiler's loop lowering or lifter.
use super::*;

fn program() -> Program {
    crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub fn visit(xs: Vec<u32>)
    reads {}
    reads { for i in 0..xs.len() {} }
{
    for i in 0..xs.len() {}
}"#,
    )
    .unwrap()
}

#[test]
fn moving_the_loop_away_from_the_tail_invalidates_decomposition() {
    let mut p = program();
    p.methods[0].code.push(Step::Drop);
    assert!(units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .unwrap()
        .contains("terminal vector loop"));
}

#[test]
fn a_changed_increment_cannot_skip_every_other_item() {
    let mut p = program();
    let Some(Step::While(_, body)) = p.methods[0].code.last_mut() else {
        panic!()
    };
    let index = body.len() - 4;
    assert_eq!(body[index], Expr::literal(Ty::U32, 1).code[0]);
    body[index] = Expr::literal(Ty::U32, 2).code.remove(0);
    assert!(units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .unwrap()
        .contains("fixed index increment"));
}

#[test]
fn a_changed_exit_test_invalidates_the_range_proof() {
    let mut p = program();
    let Some(Step::While(test, _)) = p.methods[0].code.last_mut() else {
        panic!()
    };
    test.clear();
    assert!(units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .unwrap()
        .contains("terminal vector loop"));
}

#[test]
fn an_assignment_to_the_controller_is_rejected_even_inside_a_branch() {
    let mut p = program();
    let Some(Step::While(_, body)) = p.methods[0].code.last_mut() else {
        panic!()
    };
    body.insert(0, Step::If(vec![], vec![Step::Set(1)]));
    assert!(units(&p, &exports(&p).collect::<Vec<_>>())
        .err()
        .unwrap()
        .contains("carry local state"));
}

#[test]
fn the_same_vector_argument_and_index_are_used_in_the_item_proof() {
    let p = program();
    let proof = units(&p, &exports(&p).collect::<Vec<_>>()).unwrap();
    assert_eq!(proof.len(), 2);
    assert_eq!(proof[0].item, None);
    assert_eq!(proof[1].item, Some("i"));
    assert!(proof[1]
        .method
        .code
        .windows(3)
        .any(|steps| { matches!(steps, [Step::Get(1), Step::Set(1), Step::Get(0)]) }));
}
