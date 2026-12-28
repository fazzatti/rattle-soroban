//! Raw 64-bit SDK Val operations. This layer never dereferences a handle.
use super::*;
use I::{I64Const as K, LocalGet as G};

impl Body<'_> {
    pub(super) fn wire(&mut self, op: &Wire) {
        match op {
            Wire::FromPayload => {
                self.ops(&[G(0)]);
                self.invoke(Helper::Word(Ty::U64, 0));
            }
            Wire::Payload => {
                self.ops(&[G(0)]);
                self.invoke(Helper::Pack(Ty::U64));
            }
            Wire::ShallowEq => self.ops(&[G(0), G(1), I::I64Eq, I::I64ExtendI32U]),
            Wire::Object => {
                self.object_tag();
                self.ops(&[I::I64ExtendI32U]);
            }
            Wire::Tag => {
                let tag = self.temp();
                self.ops(&[
                    G(0),
                    K(255),
                    I::I64And,
                    I::LocalTee(tag),
                    K(127),
                    G(tag),
                    K(15),
                    I::I64LtU,
                ]);
                self.object_tag();
                self.ops(&[I::I32Or, I::Select, K(32), I::I64Shl, K(4), I::I64Or]);
            }
            Wire::Good => self.good_val(),
        }
    }

    // Guest object tags occupy 64..=79 in protocol 30.
    fn object_tag(&mut self) {
        self.ops(&[G(0), K(0xf0), I::I64And, K(64), I::I64Eq]);
    }

    fn good_val(&mut self) {
        let tag = self.temp();
        self.ops(&[
            G(0),
            K(255),
            I::I64And,
            I::LocalSet(tag),
            // The only canonical Boolean and void words are 0, 1 and 2.
            G(0),
            K(2),
            I::I64LeU,
            // Error kind 0 permits any contract code. Other kinds and
            // codes must both be members of the host error enums.
            G(tag),
            K(3),
            I::I64Eq,
            G(0),
            I::I32WrapI64,
            I::I32Const(3),
            I::I32Eq,
            G(0),
            I::I32WrapI64,
            I::I32Const(10 << 8),
            I::I32LtU,
            G(0),
            K(10 << 32),
            I::I64LtU,
            I::I32And,
            I::I32Or,
            I::I32And,
            I::I32Or,
            // I32, U32 and object handles have no minor field.
            G(tag),
            K(1),
            I::I64Or,
            K(5),
            I::I64Eq,
        ]);
        self.object_tag();
        self.ops(&[
            I::I32Or,
            G(0),
            K(0xffff_ff00),
            I::I64And,
            I::I64Eqz,
            I::I32And,
            I::I32Or,
            // Small numeric values use 56 bits. Short symbols use 54.
            G(tag),
            K(6),
            I::I64Sub,
            K(8),
            I::I64LtU,
            I::I32Or,
            G(tag),
            K(14),
            I::I64Eq,
            G(0),
            K(1 << 62),
            I::I64LtU,
            I::I32And,
            I::I32Or,
            I::I64ExtendI32U,
        ]);
    }
}
