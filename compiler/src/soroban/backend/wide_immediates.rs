//! A small SDK I256 or U256 contains its entire payload above the tag.
//! Complete common operations in a Wasm word, retaining the host path for
//! boxed inputs, unrepresentable outputs and every arithmetic failure.
use super::*;
use I::{I64Const as K, LocalGet as G};

impl Body<'_> {
    pub(super) fn wide_immediate(&mut self, op: &str, ty: &Ty, signed: bool) {
        let instruction = match op {
            "+" => I::I64Add,
            "-" => I::I64Sub,
            "*" => I::I64Mul,
            "/" if signed => I::I64DivS,
            "/" => I::I64DivU,
            "%" | "rem_euclid" if signed => I::I64RemS,
            "%" | "rem_euclid" => I::I64RemU,
            _ => return,
        };
        let tag = ty.tag().unwrap();
        // Require *both* low bytes to be exactly the expected tag. No
        // object access, conversion, aliasing or allocation on a hit.
        self.ops(&[
            G(0),
            K(tag),
            I::I64Xor,
            G(1),
            K(tag),
            I::I64Xor,
            I::I64Or,
            K(255),
            I::I64And,
            I::I64Eqz,
        ]);
        if op == "*" {
            // Limit both factors to 32 significant bits before multiplying.
            // Bias signed values by 2^31 in their tagged representation.
            // No truncated high limb can masquerade as a small product.
            for arg in 0..2 {
                self.ops(&[G(arg)]);
                if signed {
                    self.ops(&[K(1 << 39), I::I64Add]);
                }
            }
            self.ops(&[I::I64Or, K(40), I::I64ShrU, I::I64Eqz, I::I32And]);
        } else if matches!(op, "/" | "%" | "rem_euclid") {
            // The smallest signed dividend is -2^55, so -1 is a valid
            // Wasm divisor. A zero divisor must follow the SDK path.
            self.ops(&[G(1), K(tag), I::I64Ne, I::I32And]);
        }
        self.ops(&[I::If(Block::Empty)]);
        for arg in 0..2 {
            self.ops(&[G(arg), K(8), if signed { I::I64ShrS } else { I::I64ShrU }]);
        }
        let result = self.temp();
        self.ops(&[instruction, I::LocalTee(result)]);
        if signed && matches!(op, "%" | "rem_euclid") {
            // Wasm retains the dividend's sign. A negative remainder
            // differs from the SDK result by exactly |divisor|. Both
            // magnitudes are bounded by 2^55, including MIN_SMALL.
            self.ops(&[
                K(0),
                I::I64LtS,
                I::If(Block::Empty),
                G(result),
                G(1),
                K(0),
                I::I64LtS,
                I::If(Block::Result(I64)),
                K(0),
                G(1),
                K(8),
                I::I64ShrS,
                I::I64Sub,
                I::Else,
                G(1),
                K(8),
                I::I64ShrS,
                I::End,
                I::I64Add,
                I::LocalSet(result),
                I::End,
                G(result),
            ]);
        }
        // For signed results translate [-2^55,2^55) to [0,2^56).
        // An unsigned subtraction that borrowed has high bits set.
        if signed {
            self.ops(&[K(1 << 55), I::I64Add]);
        }
        self.ops(&[
            K(56),
            I::I64ShrU,
            I::I64Eqz,
            I::If(Block::Empty),
            G(result),
            K(8),
            I::I64Shl,
            K(tag),
            I::I64Or,
            I::Return,
            I::End,
            I::End,
        ]);
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/wide_immediates.rs"]
mod tests;
