import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { once } from 'node:events';
import { MessageChannel, Worker } from 'node:worker_threads';
import { decorations } from '../src/conditions.js';

const wasm = new URL('../dist/server.wasm', import.meta.url);
const workerScript = new URL('../dist/worker.js', import.meta.url);
const uri = 'file:///sample%20workspace/contr%C3%A1ct.rt';

async function connect(t, initializationOptions = {}) {
  const { port1, port2 } = new MessageChannel();
  const worker = new Worker(workerScript, { workerData: { port: port2 }, transferList: [port2] });
  t.after(async () => { port1.close(); await worker.terminate(); });
  const send = async message => {
    const reply = once(port1, 'message', { signal: AbortSignal.timeout(10000) });
    port1.postMessage({ jsonrpc: '2.0', ...message });
    return (await reply)[0];
  };
  const response = await send({ method: 'initialize', id: 1, params: { capabilities: {}, initializationOptions } });
  assert.equal(response.jsonrpc, '2.0');
  assert.equal(response.id, 1);
  assert.equal(response.result.capabilities.hoverProvider, true);
  assert.equal(response.result.capabilities.codeLensProvider.resolveProvider, false);
  port1.postMessage({ jsonrpc: '2.0', method: 'initialized', params: {} });
  return send;
}

test('the worker offers a proof action with the exact encoded URI and checked version', async t => {
  const send = await connect(t);
  const text = await readFile(new URL('../../examples/verified-counter/counter.rt', import.meta.url), 'utf8');
  await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, version: 7, languageId: 'rattle', text },
  } });
  const actions = await send({ method: 'textDocument/codeLens', id: 2, params: { textDocument: { uri } } });
  assert.equal(actions.result.length, 5);
  assert.deepEqual(actions.result[1].command, {
    title: 'Verify increment', command: 'rattle.verifyFunction', arguments: [{ uri, version: 7, name: 'increment' }],
  });
});

test('the bundled front end has no system, network or host imports', async () => {
  const module = await WebAssembly.compile(await readFile(wasm));
  assert.deepEqual(WebAssembly.Module.imports(module), []);
});

test('the packaged bridge clears proof actions on malformed or silent frames', async () => {
  const { instance } = await WebAssembly.instantiate(await readFile(wasm));
  const server = instance.exports;
  function exchange(message) {
    const bytes = Buffer.from(typeof message === 'string' ? message : JSON.stringify(message));
    const offset = server.input(bytes.length);
    new Uint8Array(server.memory.buffer, offset, bytes.length).set(bytes);
    const reply = server.dispatch();
    const size = server.output_len();
    return size ? JSON.parse(Buffer.from(server.memory.buffer, reply, size).toString('utf8')) : null;
  }

  const text = await readFile(new URL('../../examples/verified-counter/counter.rt', import.meta.url), 'utf8');
  assert.equal(exchange({ id: 1, method: 'initialize', params: {} }).id, 1);
  const document = { uri, languageId: 'rattle', version: 4, text };
  assert.equal(exchange({ method: 'textDocument/didOpen', params: { textDocument: document } }).method,
    'textDocument/publishDiagnostics');
  const query = { method: 'textDocument/codeLens', params: { textDocument: { uri } } };
  assert.equal(exchange({ id: 2, ...query }).result[1].command.command, 'rattle.verifyFunction');
  assert.equal(exchange('{'), null);
  const next = exchange({ id: 3, ...query });
  assert.equal(next.id, 3);
  assert.deepEqual(next.result[1].command.arguments, [{ uri, version: 4, name: 'increment' }]);
  assert.equal(exchange({ method: 'initialized', params: {} }), null);
});

test('the isolated worker publishes a diagnostic and clears it on a new version', async t => {
  const send = await connect(t);
  const invalid = await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, languageId: 'rattle', version: 1, text: '#![no_std]\n#[contract] pub fn f() -> u32 { true }' },
  } });
  assert.equal(invalid.method, 'textDocument/publishDiagnostics');
  assert.equal(invalid.params.uri, uri);
  assert.match(invalid.params.diagnostics[0].message, /expected U32, got Bool/);
  const valid = await send({ method: 'textDocument/didChange', params: {
    textDocument: { uri, version: 2 }, contentChanges: [{ text: '#![no_std]\n#[contract] pub fn f() -> u32 { 1 }' }],
  } });
  assert.deepEqual(valid.params, { uri, version: 2, diagnostics: [] });
  const shutdown = await send({ method: 'shutdown', id: 2, params: null });
  assert.equal(shutdown.result, null);
});


test('the installed front end reads the full contract corpus without running proofs', async t => {
  const { readdir } = await import('node:fs/promises');
  const send = await connect(t);
  const diagnostics = [];
  let count = 0;
  for (const root of ['examples', 'compiler/tests/fixtures', 'compiler/tests/parity']) {
    const dir = new URL('../../' + root + '/', import.meta.url);
    const files = await readdir(dir, { recursive: true });
    for (const file of files.filter(p => p.endsWith('.rt') && !p.split('/').includes('out'))) {
      const text = await readFile(new URL(file, dir), 'utf8');
      const response = await send({ method: 'textDocument/didOpen', params: {
        textDocument: { uri, languageId: 'rattle', version: ++count, text },
      } });
      for (const item of response.params.diagnostics) {
        diagnostics.push([root, file.replaceAll('\\', '/'), item]);
      }
    }
  }
  assert.ok(count >= 143);
  // Only the CLI may open the Wasm next to these sources. Pin the macro
  // location and the suggested action for the caller and the implementation.
  const needsFile = (name, line) => ['compiler/tests/parity', `files/${name}.rt`, {
    severity: 3, source: 'Rattle',
    range: { start: { line, character: 17 }, end: { line, character: 31 } },
    message: 'Live checking needs the Wasm file referenced by contractimport!. Save the file and run Verify Current Contract.',
  }];
  diagnostics.sort((a, b) => a[1].localeCompare(b[1]));
  assert.deepEqual(diagnostics, [needsFile('contract', 5), needsFile('desk', 6)]);
});

test('the large RWA contract remains navigable after an incomplete edit', async t => {
  const send = await connect(t);
  const text = await readFile(new URL('../../examples/rwa/rwa.rt', import.meta.url), 'utf8');
  await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, languageId: 'rattle', version: 1, text: text.trimEnd().slice(0, -1) },
  } });
  const reply = await send({ method: 'textDocument/documentSymbol', id: 2, params: { textDocument: { uri } } });
  const body = reply.result.find(item => item.name === 'impl ParticipationToken');
  assert.ok(body.children.length >= 20);
  assert.ok(body.children.some(item => item.name === 'transfer'));
});

test('the Wasm server can jump to the bundled Rust for every supported SDK method', async t => {
  const sdkLocations = JSON.parse(await readFile(new URL('../dist/sdk-locations.json', import.meta.url)));
  const sdk = JSON.parse(await readFile(new URL('../server/src/sdk.json', import.meta.url)));
  const send = await connect(t, { sdkLocations });
  let version = 0;
  for (const [owner, type] of Object.entries(sdk.types)) {
    const entries = Object.entries(type.methods);
    const lines = entries.map(([name, method]) => {
      const receiver = /\((?:&(?:mut )?|mut )?self\b/.test(method.signature) ? 'v.' : owner + '::';
      return `fn example_${name}(v: ${owner}) { ${receiver}${name}(); }`;
    });
    await send({ method: 'textDocument/didOpen', params: {
      textDocument: { uri, languageId: 'rattle', version: ++version, text: lines.join('\n') },
    } });
    for (const [line, [name]] of entries.entries()) {
      const character = lines[line].lastIndexOf(name + '(');
      const reply = await send({ method: 'textDocument/definition', id: line + 2, params: {
        textDocument: { uri }, position: { line, character },
      } });
      const key = owner + '.' + name;
      assert.ok(sdkLocations[key], key);
      assert.deepEqual(reply.result, sdkLocations[key], key);
    }
  }
});

test('the Wasm worker explains grouped conditions without invoking a proof', async t => {
  const send = await connect(t);
  const text = await readFile(new URL('../../examples/verified-counter/counter.rt', import.meta.url), 'utf8');
  const opened = await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, languageId: 'rattle', version: 4, text },
  } });
  assert.deepEqual(opened.params.diagnostics, []);
  const response = await send({ id: 8, method: 'rattle/specifications', params: { textDocument: { uri } } });
  assert.equal(response.result.version, 4);
  assert.deepEqual(response.result.lines, [10, 25, 31, 47, 54, 60]);
  assert.equal(response.result.hints[2].text, 'Applies 2 conditions with key = COUNT');
  assert.equal(response.result.hints[0].text, 'May read only key from instance storage');
});

test('a rewritten range gets its new inclusive bound in the same unsaved buffer', async t => {
  const send = await connect(t);
  const text = '#![no_std]\n#[contract] pub fn f(x:u32)\n requires { x > 3 && x < 7 }\n{}';
  await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, languageId: 'rattle', version: 1, text },
  } });
  await send({ method: 'textDocument/didChange', params: {
    textDocument: { uri, version: 2 }, contentChanges: [{ text: text.replace('<', '<=') }],
  } });
  const response = await send({ id: 5, method: 'rattle/specifications', params: { textDocument: { uri } } });
  assert.equal(response.result.version, 2);
  assert.deepEqual(response.result.hints, [{ header: [1, 1], start: 2, end: 2, text: 'x must be greater than 3 and at most 7' }]);
});

// Use the actual source's line lengths for the editor decoration positions.
function editorAt(text, needle) {
  const lines = text.split('\n');
  const line = lines.findIndex(value => value.includes(needle));
  assert.notEqual(line, -1, needle);
  return {
    selection: { active: { line } },
    document: {
      lineAt(index) {
        const end = { line: index, character: lines[index].length };
        return { range: { end, with: (start, finish) => ({ start, end: finish }) } };
      },
    },
  };
}

test('the counter increment signature shows all seven lines and no neighboring method', async t => {
  const send = await connect(t);
  const text = await readFile(new URL('../../examples/verified-counter/counter.rt', import.meta.url), 'utf8');
  await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, languageId: 'rattle', version: 1, text },
  } });
  const { result } = await send({ id: 3, method: 'rattle/specifications', params: { textDocument: { uri } } });
  const editor = editorAt(text, 'pub fn increment(');
  const options = decorations(editor, result.hints, 'active');
  assert.deepEqual(options.map(item => item.range.end.line), [32, 33, 34, 35, 36, 37, 38]);
  assert.equal(options[0].renderOptions.after.contentText, 'May read only COUNT from instance storage');
  assert.equal(options[6].renderOptions.after.contentText, 'COUNT must hold the returned value');
  assert.equal(options[6].range.end.character, text.split('\n')[38].length);
});

test('the read_count definition shows both rules without either application', async t => {
  const send = await connect(t);
  const text = await readFile(new URL('../../examples/verified-counter/counter.rt', import.meta.url), 'utf8');
  await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, languageId: 'rattle', version: 1, text },
  } });
  const { result } = await send({ id: 3, method: 'rattle/specifications', params: { textDocument: { uri } } });
  const editor = editorAt(text, 'conditions read_count(');
  const options = decorations(editor, result.hints, 'active');
  assert.deepEqual(options.map(item => item.range.end.line), [11, 12]);
  assert.equal(options[1].renderOptions.after.contentText, 'Must return the previous value at key (0 if absent)');
});

test('a getter header shows its own bound key without expanding the declaration elsewhere', async t => {
  const send = await connect(t);
  const text = await readFile(new URL('../../examples/verified-counter/counter.rt', import.meta.url), 'utf8');
  await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, languageId: 'rattle', version: 1, text },
  } });
  const { result } = await send({ id: 3, method: 'rattle/specifications', params: { textDocument: { uri } } });
  const editor = editorAt(text, 'pub fn restricted_get(');
  const options = decorations(editor, result.hints, 'active');
  assert.equal(options.length, 1);
  assert.equal(options[0].range.end.line, 55);
  assert.equal(options[0].renderOptions.after.contentText, 'Applies 2 conditions with key = GUARDED');
});

test('the RWA batch_mint signature places each loop hint on its own closing line', async t => {
  const send = await connect(t);
  const text = await readFile(new URL('../../examples/rwa/rwa.rt', import.meta.url), 'utf8');
  const opened = await send({ method: 'textDocument/didOpen', params: {
    textDocument: { uri, languageId: 'rattle', version: 1, text },
  } });
  assert.deepEqual(opened.params.diagnostics, []);
  const { result } = await send({ id: 3, method: 'rattle/specifications', params: { textDocument: { uri } } });
  const editor = editorAt(text, 'pub fn batch_mint(');
  const start = editor.selection.active.line;
  const options = decorations(editor, result.hints, 'active');
  assert.deepEqual(options.map(item => item.range.end.line - start), [1, 2, 6, 7, 11, 17, 21, 22]);
  assert.equal(options[1].renderOptions.after.contentText, 'May read only from Members[symbol_short!("manager")]');
  assert.equal(options[2].renderOptions.after.contentText, 'May read only the listed storage entries for each i in 0..to_list.len()');
  assert.equal(options[4].renderOptions.after.contentText, 'May change only the listed storage entries for each i in 0..to_list.len()');
  assert.equal(options[6].renderOptions.after.contentText, 'Must hold for each i in 0..to_list.len()');
  editor.selection.active.line = start + 15;
  const [calls] = decorations(editor, result.hints, 'active');
  assert.equal(calls.range.end.line, start + 17);
  assert.equal(calls.renderOptions.after.contentText, 'Must make the specified calls with these arguments for each i in 0..to_list.len()');
});
