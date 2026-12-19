// Execute the emitted bytes in a real Wasm engine, independently of the
// symbolic interpreter. These mocks cover only the imports of the examples.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const load = async (path, imports) =>
  (await WebAssembly.instantiate(readFileSync(path), imports)).instance.exports;

const [counterPath, helloPath] = process.argv.slice(2);
const u32 = n => BigInt.asIntN(64, (BigInt(n) << 32n) | 4n);
const payload = v => Number(BigInt.asUintN(64, v) >> 32n);
const slot = (key, kind) => {
  assert.equal(key, 175350020366n);
  assert.equal(kind, 2n);
};
let value;
let writes = 0;
const counter = await load(counterPath, {
  l: {
    0(key, kind) {
      slot(key, kind);
      return value === undefined ? 0n : 1n;
    },
    1(key, kind) {
      slot(key, kind);
      assert.notEqual(value, undefined);
      return value;
    },
    _(key, next, kind) {
      slot(key, kind);
      ++writes;
      value = next;
      return 2n;
    },
  },
});

assert.equal(counter.get(), u32(0));
assert.equal(value, undefined);
assert.equal(counter.increment(), u32(1));
assert.equal(counter.increment(), u32(2));
assert.equal(counter.get(), u32(2));
assert.equal(writes, 2);
value = u32(0xfffffffe);
assert.equal(counter.increment(), u32(0xffffffff));
assert.equal(counter.get(), u32(0xffffffff));
assert.throws(counter.increment, WebAssembly.RuntimeError);
assert.equal(value, u32(0xffffffff));
value = 1n; // Bool(true), not a counter
assert.throws(counter.get, WebAssembly.RuntimeError);
assert.throws(counter.increment, WebAssembly.RuntimeError);
assert.equal(value, 1n);
assert.equal(writes, 3);

let message;
const hello = await load(helloPath, {
  b: {
    i(start, length) {
      assert.equal(start & 0xffffffffn, 4n);
      assert.equal(length & 0xffffffffn, 4n);
      const bytes = new Uint8Array(hello.memory.buffer, payload(start), payload(length));
      message = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
      return 73n;
    },
  },
});
assert.equal(hello.hello(), 73n);
assert.equal(message, "Hello, World!");
console.log("Wasm execution passed: Hello World, missing, consecutive increments, maximum, malformed.");
