//! Unicode 17 tables built from the pinned guest toolchain. See
//! compiler/tests/unicode/ for the generator and comparison.
#[cfg(feature = "compiler")]
#[path = "stdlib/unicode_packed.rs"]
mod packed;
#[cfg(feature = "compiler")]
pub(super) use packed::Packed;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Unicode {
    Properties,
    Sigma,
    Lower,
    Upper,
}

impl Unicode {
    // Verified against every scalar by tests/unicode/generator.rs.
    // Unicode 17 has a single expanding lowercase mapping.
    pub const LOWER_SUFFIX: (char, char) = ('İ', '\u{307}');
}

#[cfg(feature = "compiler")]
impl Unicode {
    // Range starts in ascending scalar order. The eight low property
    // bits share a word with the start. A mapping needs two words.
    pub fn ranges(self) -> (&'static [u8], usize) {
        match self {
            Self::Properties => (include_bytes!("stdlib/properties.bin"), 4),
            Self::Sigma => (include_bytes!("stdlib/sigma.bin"), 4),
            Self::Lower => (include_bytes!("stdlib/lower.bin"), 8),
            Self::Upper => (include_bytes!("stdlib/upper.bin"), 8),
        }
    }

    pub fn expansions(self) -> &'static [u8] {
        if self == Self::Upper {
            include_bytes!("stdlib/upper-expansions.bin")
        } else {
            include_bytes!("stdlib/lower-expansions.bin")
        }
    }

    // Exact constants in the verifier. The fourth slot of a case
    // expansion carries its length, including a single mapped scalar.
    pub fn lookup(self, point: u32, index: u32) -> u32 {
        let word = |bytes: &[u8], offset| {
            u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
        };
        let (data, stride) = self.ranges();
        let packed = matches!(self, Self::Properties | Self::Sigma);
        let mut lo = 0;
        let mut hi = data.len() / stride;
        while hi > lo + 1 {
            let mid = (lo + hi) / 2;
            let start = word(data, mid * stride) >> if packed { 8 } else { 0 };
            if point < start {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        if packed {
            return word(data, lo * stride) & 255;
        }
        let code = word(data, lo * stride + 4);
        if code >= 1 << 31 {
            let offset = code & 0x7fff_ffff;
            word(self.expansions(), (offset + 4 * ((index + 1) % 4)) as usize)
        } else {
            match index {
                0 => point + code - 0x110000,
                3 => 1,
                _ => 0,
            }
        }
    }
}
