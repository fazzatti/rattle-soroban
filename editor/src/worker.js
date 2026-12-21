// The only executable input is the server shipped in this VSIX. Contract
// text crosses this boundary as data; the Wasm module has no host imports.
const { workerData: { port } } = require('node:worker_threads');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');

const binary = new WebAssembly.Module(readFileSync(join(__dirname, 'server.wasm')));
const server = new WebAssembly.Instance(binary).exports;

port.on('message', message => {
  if (message.method === 'exit') {
    port.close();
    return;
  }
  const bytes = Buffer.from(JSON.stringify(message));
  const pointer = server.input(bytes.length);
  // Allocation or dispatch can grow linear memory and invalidate old views.
  new Uint8Array(server.memory.buffer, pointer, bytes.length).set(bytes);
  const response = server.dispatch();
  const size = server.output_len();
  if (size) {
    const text = Buffer.from(server.memory.buffer, response, size).toString('utf8');
    port.postMessage({ jsonrpc: '2.0', ...JSON.parse(text) });
  }
});
