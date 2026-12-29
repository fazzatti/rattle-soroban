// Pinned independently of the compiler's conversion implementation.
// Rust 1.96.0 core/src/convert/{num,mod}.rs and core/src/char/convert.rs.
// A row partitions all fourteen destinations by TryFrom::Error.
// Infallible also witnesses From and Into. The standalone no_std probe
// checks every cell, including the missing impls, with the target rustc.
macro_rules! conversion_rows {
    ($row:ident) => {
        $row!(u8;
            Infallible: [u8, u16, u32, u64, u128, usize, i16, i32, i64, i128, isize, char],
            TryFromIntError: [i8, bool],
        );
        $row!(u16;
            Infallible: [u16, u32, u64, u128, usize, i32, i64, i128],
            TryFromIntError: [u8, i8, i16, isize, bool],
            Unsupported: [char],
        );
        $row!(u32;
            Infallible: [u32, u64, u128, i64, i128],
            TryFromIntError: [u8, u16, usize, i8, i16, i32, isize, bool],
            CharTryFromError: [char],
        );
        $row!(u64;
            Infallible: [u64, u128, i128],
            TryFromIntError: [u8, u16, u32, usize, i8, i16, i32, i64, isize, bool],
            Unsupported: [char],
        );
        $row!(u128;
            Infallible: [u128],
            TryFromIntError: [u8, u16, u32, u64, usize, i8, i16, i32, i64, i128, isize, bool],
            Unsupported: [char],
        );
        $row!(usize;
            Infallible: [usize],
            TryFromIntError: [u8, u16, u32, u64, u128, i8, i16, i32, i64, i128, isize],
            Unsupported: [bool, char],
        );
        $row!(i8;
            Infallible: [i8, i16, i32, i64, i128, isize],
            TryFromIntError: [u8, u16, u32, u64, u128, usize, bool],
            Unsupported: [char],
        );
        $row!(i16;
            Infallible: [i16, i32, i64, i128, isize],
            TryFromIntError: [u8, u16, u32, u64, u128, usize, i8, bool],
            Unsupported: [char],
        );
        $row!(i32;
            Infallible: [i32, i64, i128],
            TryFromIntError: [u8, u16, u32, u64, u128, usize, i8, i16, isize, bool],
            Unsupported: [char],
        );
        $row!(i64;
            Infallible: [i64, i128],
            TryFromIntError: [u8, u16, u32, u64, u128, usize, i8, i16, i32, isize, bool],
            Unsupported: [char],
        );
        $row!(i128;
            Infallible: [i128],
            TryFromIntError: [u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, isize, bool],
            Unsupported: [char],
        );
        $row!(isize;
            Infallible: [isize],
            TryFromIntError: [u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128],
            Unsupported: [bool, char],
        );
        $row!(bool;
            Infallible: [u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, bool],
            Unsupported: [char],
        );
        $row!(char;
            Infallible: [u32, u64, u128, char],
            TryFromCharError: [u8, u16, usize],
            Unsupported: [i8, i16, i32, i64, i128, isize, bool],
        );
    };
}
