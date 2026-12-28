use super::*;

#[test]
fn share_only_high_products_that_are_used_or_already_available() {
    for (ty, part, shared) in [
        (Ty::U32, CarryPart::Pair, false),
        (Ty::U64, CarryPart::Low, false),
        (Ty::U64, CarryPart::High, true),
        (Ty::U64, CarryPart::Pair, true),
        (Ty::U128, CarryPart::Low, true),
        (Ty::U128, CarryPart::Pair, true),
    ] {
        let mut layout = Layout::default();
        let ret = if part == CarryPart::Pair {
            Ty::Tuple(vec![ty.clone(); 2])
        } else {
            ty.clone()
        };
        layout.intern(Helper::Typed(Call {
            op: Op::CarryProduct(part),
            args: vec![ty; 4],
            ret,
        }));
        let mut body = Body {
            layout: &mut layout,
            imports: &mut Pool::default(),
            defs: &Defs::default(),
            code: Adapter::default(),
            next: 2,
            probe: false,
            optional: false,
            capture: None,
            shared_limbs: None,
        };
        assert_eq!(body.share_upper_limb(), shared);
        let result = body.high_product(0, 1);
        if shared {
            assert_eq!(result, 2);
            assert_eq!(body.code.checks, [(2, 1)]);
            assert!(matches!(
                body.layout.helpers.as_slice(),
                [Helper::Typed(_), Helper::MulHigh]
            ));
        } else {
            assert!(body.code.checks.is_empty());
            assert!(body.code.ops.iter().any(|op| matches!(op, I::I64Mul)));
        }
        // If the original request was inlined, establish an independent
        // user of the shared kernel. The next site reuses that exact id.
        let id = body.layout.intern(Helper::MulHigh);
        let uses = body.layout.uses[id as usize];
        let second = body.high_product(result, 0);
        assert_ne!(second, result);
        assert_eq!(body.code.checks.last().unwrap().1, id);
        assert_eq!(body.layout.uses[id as usize], uses + 1);
        assert_eq!(body.layout.helpers.len(), 2);
    }
}
