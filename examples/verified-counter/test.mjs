// Run the counter in a real Wasm engine with mock instance storage.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const u32 = (n) => BigInt.asIntN(64, (BigInt(n) << 32n) | 4n);
const slot = (key, kind) => {
  assert.equal(key, 175350020366n);
  assert.equal(kind, 2n);
};
let value;
let writes = 0;
const { instance } = await WebAssembly.instantiate(readFileSync(process.argv[2]), {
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

const counter = instance.exports;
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
console.log("Counter passed for empty storage, increments, overflow and invalid types.");
