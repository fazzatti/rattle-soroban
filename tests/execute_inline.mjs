// Independent Wasm execution with mock Soroban ledger imports. Inputs are
// passed as raw tagged i64s, including deliberately malformed encodings.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const [counterPath, scorePath] = process.argv.slice(2);
const u32 = (n) => BigInt.asIntN(64, (BigInt(n) << 32n) | 4n);
const MAX = 0xffffffff;

async function load(path, key) {
  const ledger = { value: undefined, reads: 0, writes: 0 };
  function check(symbol, kind) {
    assert.equal(symbol, key);
    assert.equal(kind, 2n);
  }
  const { instance } = await WebAssembly.instantiate(readFileSync(path), {
    l: {
      0(symbol, kind) {
        check(symbol, kind);
        ++ledger.reads;
        return ledger.value === undefined ? 0n : 1n;
      },
      1(symbol, kind) {
        check(symbol, kind);
        ++ledger.reads;
        assert.notEqual(ledger.value, undefined);
        return ledger.value;
      },
      _(symbol, value, kind) {
        check(symbol, kind);
        assert.equal(value & 0xffffffffn, 4n);
        ++ledger.writes;
        ledger.value = value;
        return 2n;
      },
    },
  });
  return [instance.exports, ledger];
}

const [counter, count] = await load(counterPath, 175350020366n);
assert.equal(counter.get(), u32(0));
assert.equal(count.value, undefined);
assert.equal(counter.add(u32(0)), u32(0));
assert.equal(count.value, u32(0));
assert.equal(counter.add(u32(42)), u32(42));
assert.equal(counter.add(u32(MAX - 42)), u32(MAX));
assert.equal(counter.get(), u32(MAX));
assert.equal(counter.add(u32(0)), u32(MAX));
assert.throws(() => counter.add(u32(1)), WebAssembly.RuntimeError);
assert.equal(count.value, u32(MAX));
assert.equal(count.writes, 4);

const [score, points] = await load(scorePath, 243257960974n);
assert.equal(score.award(u32(11), u32(7)), u32(18));
assert.equal(points.value, u32(18));
assert.throws(() => score.award(u32(MAX), u32(1)), WebAssembly.RuntimeError);
assert.throws(() => score.award(u32(MAX), u32(0)), WebAssembly.RuntimeError);
assert.equal(points.value, u32(18));
assert.equal(points.writes, 1);

for (const malformed of [1n, 0x104n, u32(7) | (1n << 31n)]) {
  const before = { ...count };
  const beforeScore = { ...points };
  assert.throws(() => counter.add(malformed), WebAssembly.RuntimeError);
  assert.throws(() => score.award(malformed, u32(1)), WebAssembly.RuntimeError);
  assert.throws(() => score.award(u32(0), malformed), WebAssembly.RuntimeError);
  assert.deepEqual(count, before);
  assert.deepEqual(points, beforeScore);
  count.value = malformed;
  assert.throws(counter.get, WebAssembly.RuntimeError);
  assert.throws(() => counter.add(u32(1)), WebAssembly.RuntimeError);
  assert.equal(count.value, malformed);
  assert.equal(count.writes, 4);
}
console.log("Wasm execution passed for add and award, including malformed arguments and overflow.");
