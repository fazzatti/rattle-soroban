// Execute hello() with the string constructor supplied by a mock host.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const payload = (word) => Number(BigInt.asUintN(64, word) >> 32n);
let message;
const { instance: hello } = await WebAssembly.instantiate(readFileSync(process.argv[2]), {
  b: {
    i(start, length) {
      assert.equal(start & 0xffffffffn, 4n);
      assert.equal(length & 0xffffffffn, 4n);
      const bytes = new Uint8Array(hello.exports.memory.buffer, payload(start), payload(length));
      message = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
      return 73n;
    },
  },
});
assert.equal(hello.exports.hello(), 73n);
assert.equal(message, "Hello, World!");
console.log(message);
