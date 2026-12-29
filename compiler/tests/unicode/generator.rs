//! Run with the SDK toolchain. The result is part of the compiler so
//! the host's own Unicode version never changes contract semantics.
mod projections;
#[path = "../../src/soroban/unicode.rs"]
mod unicode;
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};
use unicode::{Packed, Unicode};

fn compact(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_le_bytes());
}
fn emit(root: &Path, name: &str, bytes: &[u8], write: bool) {
    let file = root.join(name);
    if write {
        fs::write(&file, bytes).unwrap();
    } else {
        assert_eq!(
            fs::read(&file).unwrap().as_slice(),
            bytes,
            "regenerate {name} with the SDK toolchain"
        );
    }
    eprintln!("{} bytes in {name}", bytes.len());
}

#[derive(Default)]
struct Mappings {
    pairs: Vec<u8>,
    expansions: Vec<u8>,
    last: Option<u32>,
}

impl Mappings {
    fn push(&mut self, c: char, mut mapped: impl Iterator<Item = char>) {
        let x = mapped.next().unwrap() as u32;
        let code = if let Some(y) = mapped.next() {
            let tag = (self.expansions.len() as u32) | 0x8000_0000;
            let z = mapped.next();
            compact(&mut self.expansions, if z.is_some() { 3 } else { 2 });
            for ch in [x, y as u32, z.map_or(0, u32::from)] {
                compact(&mut self.expansions, ch)
            }
            assert!(mapped.next().is_none());
            tag
        } else {
            0x110000 + x - c as u32
        };
        if self.last != Some(code) {
            compact(&mut self.pairs, c as u32);
            compact(&mut self.pairs, code);
            self.last = Some(code);
        }
    }
}

const END: u32 = 0x11_0000;

// Final_Sigma first skips Case_Ignorable scalars, even when they are
// also Cased. Neither of those properties is a stable public char API.
// Probe the pinned toolchain with the scalar before a sigma. A cased
// predecessor suffices alone, an ignored one passes the 'A' through.
fn sigma_class(c: char) -> u32 {
    let mut input = String::with_capacity(8);
    input.push(c);
    input.push('Σ');
    if input.to_lowercase().ends_with('ς') {
        return 1;
    }
    input.insert(0, 'A');
    if input.to_lowercase().ends_with('ς') {
        return 2;
    }
    0
}

// Independent check in the opposite direction. A nonignored cased
// successor cancels the final form. A following 'A' also cancels it
// across a run of ignored scalars, never across a word boundary.
fn check_sigma(c: char, expected: u32) {
    let class = Unicode::Sigma.lookup(c as u32, 0);
    assert_eq!(class, expected, "sigma class of {c:?}");
    let mut input = String::from("AΣ");
    input.push(c);
    assert_eq!(
        input.to_lowercase().starts_with("aς"),
        class != 1,
        "sigma before {c:?}"
    );
    input.push('A');
    assert_eq!(
        input.to_lowercase().starts_with("aς"),
        class == 0,
        "sigma before {c:?} and A"
    );
}

fn check_case(table: Unicode, ch: char, mut mapped: impl Iterator<Item = char>) -> [u32; 3] {
    let row = std::array::from_fn(|_| mapped.next().map_or(END, u32::from));
    assert!(mapped.next().is_none());
    let n = row.iter().filter(|v| **v != END).count() as u32;
    for (i, expected) in row.iter().enumerate() {
        let point = table.lookup(ch as u32, i as u32);
        assert_eq!(
            point,
            if *expected == END { 0 } else { *expected },
            "{table:?} of {ch:?} [{i}]"
        );
    }
    assert_eq!(table.lookup(ch as u32, 3), n, "{table:?} of {ch:?} length");
    row
}

// Decode the packed representation with ordinary slices and a predecessor
// search on start positions, independent of the Wasm's mask and branches.
// Include the surrogate gap here. The guest rejects it before consulting
// these tables, which the executable oracle checks separately.
fn check_packed(table: Unicode, size: usize, longest: usize) {
    let p: &Packed = table.packed(u8::MAX);
    let bytes = projections::size(p);
    assert_eq!(bytes, size, "guest data for {table:?}");
    let words = |data: &[u8]| {
        assert_eq!(data.len() % 2, 0);
        data.chunks_exact(2)
            .map(|word| u16::from_le_bytes(word.try_into().unwrap()) as usize)
            .collect::<Vec<_>>()
    };
    let bounds = words(&p.bounds);
    let runs = words(&p.runs);
    let expansions = words(&p.expansions);
    let bits = 16 - p.page_bits;
    assert_eq!(bounds[0], 0);
    assert_eq!(*bounds.last().unwrap(), runs.len());
    let mut max_runs = 0;
    for bound in bounds.windows(2) {
        let page = &runs[bound[0]..bound[1]];
        assert_eq!(page[0] >> bits, 0);
        assert!(page.windows(2).all(|w| w[0] >> bits < w[1] >> bits));
        max_runs = max_runs.max(page.len());
    }
    assert_eq!(max_runs, longest, "longest run list for {table:?}");
    let mapping = matches!(table, Unicode::Upper | Unicode::Lower);
    let slots = if mapping { 4 } else { 1 };
    for point in 0..END {
        let value = if point < 128 {
            [p.ascii[point as usize] as u32, 0, 0, 1]
        } else if point >= p.end {
            [if mapping { point } else { p.tail as u32 }, 0, 0, 1]
        } else {
            let page = (point >> p.page_bits) as usize;
            let width = 1 << p.group_bits;
            let base = p.groups[page / width] as usize;
            assert_eq!(base % width, 0);
            let offset = p.pages[base + page % width] as usize;
            assert_eq!(offset % 2, 0);
            let list = &runs[bounds[offset / 2]..bounds[offset / 2 + 1]];
            let local = point as usize % (1 << p.page_bits);
            let end = list.partition_point(|&word| word >> bits <= local);
            let pair = list[end - 1] % (1 << bits);
            let code = p.pairs[2 * pair + point as usize % 2] as usize;
            if !mapping {
                [code as u32, 0, 0, 0]
            } else if code < 128 {
                let start = 4 * code;
                let delta = i32::from_le_bytes(p.deltas[start..start + 4].try_into().unwrap());
                [point.checked_add_signed(delta).unwrap(), 0, 0, 1]
            } else {
                let start = 4 * (code - 128);
                std::array::from_fn(|i| expansions[start + i] as u32)
            }
        };
        for (slot, &actual) in value[..slots].iter().enumerate() {
            assert_eq!(
                actual,
                table.lookup(point, slot as u32),
                "{table:?} {point:#x} [{slot}]"
            );
        }
    }
    eprintln!("{table:?} guest data {bytes} bytes, at most {max_runs} runs per page");
}

fn main() {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let root = Path::new(&args[0]);
    let (write, stream) = match args.get(1).map(String::as_str) {
        Some("--write") => (true, false),
        Some("--stream") => (false, true),
        None => (false, false),
        _ => panic!("expected [--write|--stream]"),
    };
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut properties = vec![];
    let mut sigma = vec![];
    let mut previous_class = None;
    let mut lower = Mappings::default();
    let mut upper = Mappings::default();
    let mut previous = None;
    let mut total = 0;
    for c in '\0'..=char::MAX {
        total += 1;
        let mut scratch = [0u8; 4];
        let mut prefixed = String::from("a");
        prefixed.push_str(c.encode_utf8(&mut scratch));
        let flags = [
            c.is_alphabetic(),
            c.is_numeric(),
            c.is_uppercase(),
            c.is_lowercase(),
            c.is_whitespace(),
            c.is_control(),
            c.escape_debug().nth(1) == Some('u'),
            prefixed.escape_debug().nth(2) == Some('u'),
        ]
        .into_iter()
        .enumerate()
        .fold(0, |n, (i, b)| n | ((b as u32) << i));
        let class = sigma_class(c);
        if previous_class != Some(class) {
            compact(&mut sigma, (c as u32) << 8 | class);
            previous_class = Some(class);
        }
        if !write {
            check_sigma(c, class);
            assert_eq!(
                Unicode::Properties.lookup(c as u32, 0),
                flags,
                "properties of {c:?}"
            );
            let up = check_case(Unicode::Upper, c, c.to_uppercase());
            assert!(
                up[1..].iter().all(|&v| v == END || v < 2048),
                "uppercase suffix too wide for {c:?}"
            );
            let low = check_case(Unicode::Lower, c, c.to_lowercase());
            let (source, suffix) = Unicode::LOWER_SUFFIX;
            let tail = if c == source { suffix as u32 } else { END };
            assert_eq!(low[1..], [tail, END], "lowercase expansion of {c:?}");
            if stream {
                // Keep the original scalar, mask and six slots as the first 32 bytes.
                for v in [c as u32, flags & 127].into_iter().chain(up).chain(low) {
                    out.write_all(&v.to_le_bytes()).unwrap();
                }
                // A nonignored cased scalar makes the first sigma final. A
                // boundary makes the second final. An ignored scalar does
                // neither. Compare the entire string, including c's own folds.
                let sample = format!(" {c}Σ AΣ{c}A");
                assert_eq!(sample.escape_debug().nth(2) == Some('u'), flags & 128 != 0);
                let folded = sample.to_lowercase();
                let mut utf8 = [0; 16];
                utf8[..folded.len()].copy_from_slice(folded.as_bytes());
                out.write_all(&[
                    c.to_uppercase().count() as u8,
                    c.to_lowercase().count() as u8,
                    (flags >> 7) as u8,
                    folded.len() as u8,
                ])
                .unwrap();
                out.write_all(&utf8).unwrap();
            }
        }
        if previous != Some(flags) {
            compact(&mut properties, (c as u32) << 8 | flags);
            previous = Some(flags);
        }
        lower.push(c, c.to_lowercase());
        upper.push(c, c.to_uppercase());
    }
    out.flush().unwrap();
    assert_eq!(char::UNICODE_VERSION, (17, 0, 0));
    assert_eq!(total, 0x110000 - 0x800);
    eprintln!(
        "Checked {total} scalar values, Unicode {:?}",
        char::UNICODE_VERSION
    );
    for (name, bytes) in [
        ("properties", &properties),
        ("sigma", &sigma),
        ("lower", &lower.pairs),
        ("upper", &upper.pairs),
        ("lower-expansions", &lower.expansions),
        ("upper-expansions", &upper.expansions),
    ] {
        emit(root, &format!("{name}.bin"), bytes, write)
    }
    // Regeneration writes the new source tables, but the old ones are
    // still embedded in this executable. Check after rebuilding.
    if !write {
        check_packed(Unicode::Properties, 5669, 226);
        check_packed(Unicode::Sigma, 2539, 158);
        check_packed(Unicode::Upper, 2332, 78);
        check_packed(Unicode::Lower, 1307, 51);
        projections::check();
    }
}
