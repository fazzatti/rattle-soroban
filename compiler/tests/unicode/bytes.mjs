// Only the Soroban Bytes operations used by context.rt. Each JS code unit
// represents one byte. Strings are immutable, so a write never changes an
// earlier handle. No Unicode classification or case mapping runs here.
import { strict as assert } from "node:assert";

const tag = n => (BigInt(n) << 32n) | 4n;
const small = Array.from({ length: 256 }, (_, i) => tag(i));

function u32(value) {
  const n = Number(value >> 32n);
  if (n < 0 || (small[n] ?? tag(n)) !== value) assert.fail("expected U32Val");
  return n;
}

function octet(value) {
  const n = u32(value);
  if (n > 255) assert.fail("expected a byte");
  return String.fromCharCode(n);
}

export function contextProbe(module) {
  const objects = [];
  const handles = [];
  function store(bytes) {
    const i = objects.length;
    objects.push(bytes);
    // Object handles in the guest are relative (twice the index).
    return handles[i] ??= (BigInt(i) << 33n) | 72n;
  }
  function get(w) {
    const i = Number(w >> 33n);
    if (i >= objects.length || handles[i] !== w) assert.fail("expected a live BytesObject");
    return objects[i];
  }
  function position(bytes, value) {
    const i = u32(value);
    if (i >= bytes.length) assert.fail("byte offset out of range");
    return i;
  }

  // Pinned soroban-env-common env.json, module b. Leave all other
  // imports unresolved so an unexpected dependency fails instantiation.
  const b = {
    3: (pos, len) => {
      const input = new Uint8Array(memory.buffer, u32(pos), u32(len));
      return store(String.fromCharCode(...input));
    },
    4: () => store(""),
    5: (w, pos, value) => {
      const bytes = get(w);
      const i = position(bytes, pos);
      return store(bytes.slice(0, i) + octet(value) + bytes.slice(i + 1));
    },
    6: (w, pos) => {
      const bytes = get(w);
      return small[bytes.charCodeAt(position(bytes, pos))];
    },
    8: w => tag(get(w).length),
    9: (w, value) => store(get(w) + octet(value)),
    e: (a, b) => store(get(a) + get(b)),
    f: (w, start, end) => {
      const bytes = get(w);
      const lo = u32(start);
      const hi = u32(end);
      if (lo > hi || hi > bytes.length) assert.fail("invalid byte slice");
      return store(bytes.slice(lo, hi));
    },
  };
  const { context, memory } = new WebAssembly.Instance(module, { b }).exports;
  return arg => {
    objects.length = 0;
    return get(context(arg));
  };
}
