"""Read single-memory Wasm32 declarations without instantiating the module.

The host validates instructions and types separately. Here we check section
framing, the import descriptors and the entire memory section. Sizes include
the original encoding, even when an integer has a padded LEB representation.
"""

from dataclasses import dataclass


PAGE_BYTES = 65_536
MAX_PAGES = (1 << 32) // PAGE_BYTES
# DataCount comes before Code and Data. Custom sections may occur anywhere.
ORDER = (1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 10, 11)


@dataclass(frozen=True)
class Memory:
    initial_pages: int | None  # None only if the module declares no memory.
    maximum_pages: int | None  # None if no maximum was declared.
    imported: bool
    memory_section_bytes: int  # Entire section 5 including ID and size.
    import_entry_bytes: int  # Only the memory import row, including its names.

    @property
    def initial_bytes(self):
        return None if self.initial_pages is None else self.initial_pages * PAGE_BYTES


class _Reader:
    def __init__(self, data):
        self.data = memoryview(data)
        self.pos = 0

    def remaining(self):
        return len(self.data) - self.pos

    def take(self, n):
        if n > self.remaining():
            raise ValueError("truncated Wasm data")
        start = self.pos
        self.pos += n
        return self.data[start:self.pos]

    def byte(self):
        return self.take(1)[0]

    def u32(self):
        from observations import leb
        value, self.pos = leb(self.data, self.pos)
        return value

    def name(self):
        self.take(self.u32()).tobytes().decode("utf-8")

    def limits(self, memory):
        flags = self.byte()
        # The paired guests use ordinary, unshared Wasm32 limits only.
        if flags not in (0, 1):
            raise ValueError("unsupported Wasm limits flags")
        low = self.u32()
        high = self.u32() if flags else None
        if high is not None and high < low:
            raise ValueError("Wasm maximum below minimum")
        if memory and (low > MAX_PAGES or (high is not None and high > MAX_PAGES)):
            raise ValueError("memory exceeds Wasm32 address space")
        return low, high

    def imports(self):
        for _ in range(self.u32()):
            start = self.pos
            self.name()
            self.name()
            kind = self.byte()
            if kind == 0:  # Function type index.
                self.u32()
            elif kind == 1:
                if self.byte() not in (0x70, 0x6F):
                    raise ValueError("unsupported Wasm table type")
                self.limits(memory=False)
            elif kind == 2:
                limits = self.limits(memory=True)
                yield limits, self.pos - start
            elif kind == 3:
                if self.byte() not in (0x7F, 0x7E, 0x7D, 0x7C, 0x7B, 0x70, 0x6F):
                    raise ValueError("unsupported Wasm global type")
                if self.byte() not in (0, 1):
                    raise ValueError("invalid Wasm global mutability")
            else:
                raise ValueError("unsupported Wasm import kind")


def read(data: bytes) -> Memory:
    module = _Reader(data)
    if module.take(8) != b"\0asm\x01\0\0\0":
        raise ValueError("expected a Wasm 1 module")
    previous = -1
    initial = maximum = None
    section_bytes = import_bytes = 0
    while module.remaining():
        start = module.pos
        tag = module.byte()
        section = _Reader(module.take(module.u32()))
        if tag == 0:
            section.name()
            continue
        if tag not in ORDER:
            raise ValueError(f"unsupported Wasm section {tag}")
        position = ORDER.index(tag)
        if position <= previous:
            raise ValueError("duplicate or out-of-order Wasm section")
        previous = position
        if tag == 2:
            for limits, width in section.imports():
                if initial is not None:
                    raise ValueError("multiple Wasm memories")
                initial, maximum = limits
                import_bytes = width
        elif tag == 5:
            section_bytes = module.pos - start
            count = section.u32()
            if count > 1 or (count and initial is not None):
                raise ValueError("multiple Wasm memories")
            if count:
                initial, maximum = section.limits(memory=True)
        elif tag in (8, 12):
            section.u32()
        else:
            # Other standard sections contain vectors. Check their count
            # framing and leave individual entries to the Wasm validator.
            count = section.u32()
            if count > section.remaining():
                raise ValueError("truncated Wasm section vector")
            if count:
                continue
        if section.remaining():
            raise ValueError(f"trailing bytes in Wasm section {tag}")
    return Memory(initial, maximum, bool(import_bytes), section_bytes, import_bytes)
