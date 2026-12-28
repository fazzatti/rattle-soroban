"""Memory declarations for the offline Soroban resource reader."""

import unittest

from wasm_memory import MAX_PAGES, Memory, read


HEADER = b"\0asm\1\0\0\0"


def u32(n):
    if n < 128:
        return bytes([n])
    return bytes([128 | (n & 127)]) + u32(n >> 7)


def sized(data):
    return u32(len(data)) + data


def section(tag, data):
    return bytes([tag]) + sized(data)


def imports(*entries):
    return section(2, u32(len(entries)) + b"".join(entries))


def entry(kind, descriptor, name=b"m"):
    return sized(b"env") + sized(name) + bytes([kind]) + descriptor


def memory(limits):
    return section(5, b"\1" + limits)


class WasmMemory(unittest.TestCase):
    def test_absent_unbounded_and_zero_maximum_are_distinct(self):
        self.assertEqual(read(HEADER), Memory(None, None, False, 0, 0))
        self.assertIsNone(read(HEADER).initial_bytes)
        self.assertEqual(read(HEADER + section(5, b"\0")), Memory(None, None, False, 3, 0))
        missing_max = read(HEADER + memory(b"\0\0"))
        self.assertEqual(missing_max, Memory(0, None, False, 5, 0))
        self.assertEqual(missing_max.initial_bytes, 0)
        self.assertEqual(read(HEADER + memory(b"\1\0\0")), Memory(0, 0, False, 6, 0))

    def test_exact_widths_and_full_address_space(self):
        limits = b"\1" + u32(128) + u32(MAX_PAGES)
        self.assertEqual(read(HEADER + memory(limits)), Memory(128, 65536, False, 9, 0))
        full = read(HEADER + memory(b"\0" + u32(MAX_PAGES)))
        self.assertEqual(full.initial_bytes, 1 << 32)
        # Legal padded LEBs in both the section size and page count.
        padded = b"\5\x84\0\1\0\x91\0"
        self.assertEqual(read(HEADER + padded), Memory(17, None, False, len(padded), 0))

    def test_imported_memory_among_other_descriptors(self):
        signature = section(1, b"\1\x60\0\0")
        imported = entry(2, b"\1\1\x80\x01", "é".encode() * 70)
        descriptors = imports(entry(0, b"\0"), entry(1, b"\x70\1\1\2"),
                              entry(3, b"\x7e\1"), imported, entry(3, b"\x7f\0"))
        module = HEADER + signature + descriptors + section(5, b"\0")
        self.assertEqual(read(module), Memory(1, 128, True, 3, len(imported)))
        lone = entry(2, b"\0\0")
        self.assertEqual(read(HEADER + imports(lone)), Memory(0, None, True, 0, len(lone)))

    def test_ignores_custom_payloads_and_honors_data_count_order(self):
        custom = section(0, sized(b"note") + memory(b"\1\0\1"))
        module = HEADER + custom + memory(b"\0\2") + custom
        module += section(12, b"\0") + section(10, b"\0") + section(11, b"\0")
        self.assertEqual(read(module), Memory(2, None, False, 5, 0))

    def test_multiple_or_non_wasm32_memories_are_rejected(self):
        imported = entry(2, b"\0\0")
        for data in (imports(imported, imported), imports(imported) + memory(b"\0\0"),
                     section(5, b"\2\0\1\0\1")):
            with self.subTest(data=data), self.assertRaisesRegex(ValueError, "multiple"):
                read(HEADER + data)
        for limits in (b"\1\3\2", b"\0" + u32(65537), b"\1\0" + u32(65537),
                       b"\2\1", b"\3\1\2", b"\4\1", b"\x08\1\x10"):
            for data in (memory(limits), imports(entry(2, limits))):
                with self.subTest(data=data), self.assertRaises(ValueError):
                    read(HEADER + data)

    def test_descriptors_must_end_inside_their_own_section(self):
        for bad in (entry(0, b"\x80"), entry(1, b"\x7c\0\0"), entry(1, b"\x70\1\2\1"),
                    entry(2, b"\1\1"), entry(3, b"\x70\2"), entry(3, b"\x01\0"),
                    entry(4, b"\0\0"), entry(2, b"\0\1", b"\xff"), b"\x02x"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                read(HEADER + imports(bad) + section(5, b"\0"))

    def test_truncated_invalid_or_duplicate_sections_fail_closed(self):
        with self.assertRaises(ValueError):
            read(b"\0asm\2\0\0\0")
        valid = HEADER + memory(b"\1\1\2")
        for end in range(len(valid)):
            if end != len(HEADER):
                with self.subTest(end=end), self.assertRaises(ValueError):
                    read(valid[:end])
        for data in (memory(b"\0\x80") + section(6, b"\0"), memory(b"\0\1\0"),
                     section(2, b"\0\1"), section(1, b"\1"), section(13, b"\0"),
                     section(0, b"\2x"), section(8, b"\0\0"), section(5, b"\0") * 2,
                     memory(b"\0\1") + imports(), section(10, b"\0") + section(12, b"\0"),
                     b"\5" + b"\x80" * 5 + b"\0", memory(b"\0" + u32(1 << 32))):
            with self.subTest(data=data), self.assertRaises(ValueError):
                read(HEADER + data)


if __name__ == "__main__":
    unittest.main()
