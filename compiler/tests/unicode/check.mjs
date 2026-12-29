// Consume complete 52-byte records even when a pipe splits a word.
import { readFileSync } from "node:fs";
import { strict as assert } from "node:assert";
import { contextProbe } from "./bytes.mjs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const { properties, upper, lower, upper_len, lower_len } = new WebAssembly.Instance(module).exports;
const context = contextProbe(new WebAssembly.Module(readFileSync(process.argv[3])));
const word = n => (BigInt(n) << 32n) | 4n;
const slots = [0, 1, 2, 3, 0xffffffff].map(i => ({
  arg: word(i), up: `upper[${i}]`, low: `lower[${i}]`,
}));
const exhausted = word(0x110000);
const size = 52;
let index = 0;
let calls = 0;
let pending = Buffer.alloc(0);
for await (const piece of process.stdin) {
  const buf = pending.length ? Buffer.concat([pending, piece]) : piece;
  let pos = 0;
  while (pos + size <= buf.length) {
    const ch = buf.readUInt32LE(pos);
    assert.equal(ch, index < 0xd800 ? index : index + 0x800);
    const arg = word(ch);
    const check = (i, actual, expected) => {
      if (actual !== expected) {
        const show = x => typeof x === "string" ? Buffer.from(x, "latin1").toString("hex") : x;
        assert.fail(`U+${ch.toString(16)} field ${i} got ${show(actual)}, expected ${show(expected)}`);
      }
      ++calls;
    };
    const value = i => word(buf.readUInt32LE(pos + i * 4));
    check("properties", properties(arg), value(1));
    check("upper length", upper_len(arg), word(buf[pos + 32]));
    check("lower length", lower_len(arg), word(buf[pos + 33]));
    for (let i = 0; i < slots.length; ++i) {
      const slot = slots[i];
      check(slot.up, upper(arg, slot.arg), i < 3 ? value(2 + i) : exhausted);
      check(slot.low, lower(arg, slot.arg), i < 3 ? value(5 + i) : exhausted);
    }
    const len = buf[pos + 35];
    assert.ok(len <= 16);
    const lowerBytes = buf.toString("latin1", pos + 36, pos + 36 + len);
    check("context", context(arg), lowerBytes + String.fromCharCode(buf[pos + 34]));
    ++index;
    pos += size;
  }
  pending = buf.subarray(pos);
}
assert.equal(pending.length, 0);
assert.equal(index, 0x110000 - 0x800);
assert.equal(calls, index * 14);
let traps = 0;
for (const n of [0xd800, 0xdfff, 0x110000, 0xffffffff]) {
  for (const probe of [properties, upper, lower, upper_len, lower_len, context]) {
    assert.throws(() => probe(word(n), slots[0].arg), WebAssembly.RuntimeError);
    ++traps;
  }
}
console.log(`Matched ${calls} Wasm calls on ${index} scalars and ${traps} invalid-input traps.`);
