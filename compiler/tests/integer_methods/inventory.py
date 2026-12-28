"""Check the source witnesses against installed Rust 1.96.0 core and alloc rustdoc."""
import re
import subprocess
import sys
from pathlib import Path

version = subprocess.check_output(["rustc", "--version"], text=True).split()[1]
if version != "1.96.0":
    sys.exit("Run with SDK_TOOLCHAIN=1.96.0 and install rust-docs for that toolchain.")
root = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
alloc = sys.argv[2:] == ["--alloc"]
docs = root / "share/doc/rust/html" / ("alloc" if alloc else "core")
expected = set()
core = sys.argv[2:] == ["--core"]
integers = ("i8", "u8", "i16", "u16", "isize", "usize", "i32", "u32", "i64", "u64", "i128", "u128")
pages = (
    "num/struct.Saturating", "num/struct.Wrapping", "num/struct.NonZero", "primitive.str", "str/struct.Utf8Error", "num/struct.ParseIntError", "primitive.char", "primitive.bool", "option/enum.Option", "result/enum.Result",
    "primitive.array", "cmp/enum.Ordering", "primitive.slice", "mem/union.MaybeUninit",
    "ops/struct.Range", "ops/struct.RangeInclusive", "ops/struct.RangeFrom",
    "ops/struct.RangeTo", "ops/struct.RangeToInclusive", "iter/struct.Peekable",
    "iter/trait.Iterator", "iter/trait.DoubleEndedIterator", "iter/trait.ExactSizeIterator",
) if core else (
    "boxed/struct.Box", "collections/vec_deque/struct.VecDeque", "string/struct.String",
    "collections/linked_list/struct.LinkedList", "primitive.str", "primitive.slice",
    "collections/binary_heap/struct.BinaryHeap", "collections/binary_heap/struct.PeekMut",
    "collections/btree_map/enum.Entry", "collections/btree_map/struct.VacantEntry",
    "collections/btree_map/struct.OccupiedEntry",
    "vec/struct.Vec", "collections/btree_map/struct.BTreeMap", "collections/btree_set/struct.BTreeSet",
) if alloc else [
    f"primitive.{ty}" for ty in integers
]
for page in pages:
    name = page.split(".")[-1]
    # str and slice methods from alloc appear on the primitive pages in std.
    # Use the implementation file to count each method once. The two Box
    # constructors shown in slice's documentation are defined in boxed.rs.
    primitive = alloc and name in {"str", "slice"}
    origin = docs.parent / "std" if primitive else docs
    html = (origin / f"{page}.html").read_text()
    end = 'id="implementors"' if "/trait." in page else 'id="trait-implementations"'
    implementations, boundary, _ = html.partition(end)
    if not boundary:
        sys.exit(f"Cannot locate the public methods for {name}")
    # Skip inherited slice methods on Vec and str methods on String.
    implementations = implementations.partition('id="deref-methods-')[0]
    # Each details element includes the signature and stability badge.
    entries = re.findall(r'id="(?:ty)?method\.([a-z_0-9]+)"(.*?)</details>', implementations, re.S)
    for method, body in entries:
        signature = body.partition("</section>")[0]
        if "unsafe fn" in signature or "nightly-only" in body:
            continue
        if primitive and f'href="../src/alloc/{name}.rs.html#' not in signature:
            continue
        expected.add((name, method))

cases = Path(sys.argv[1]).read_text().splitlines()
if core or alloc:
    actual = {tuple(line.partition("\t")[0].split(".")) for line in cases}
else:
    actual = {tuple(line.split("\t")[:2]) for line in cases}
if alloc or core:
    lib = "alloc" if alloc else "core"
    print(f"Rust {lib} methods with paired witnesses: {len(actual)}/{len(expected)}")
if not expected or expected != actual or len(cases) != len(actual):
    sys.exit(f"Rust API mismatch. Missing {sorted(expected-actual)}, extra {sorted(actual-expected)}")
print(f"Checked {len(expected)} safe stable methods against Rust {version} {'alloc' if alloc else 'core'} rustdoc")
