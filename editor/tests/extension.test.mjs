import { test } from 'node:test';
import assert from 'node:assert/strict';
import { EventEmitter, once } from 'node:events';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { compileFunction } from 'node:vm';
import { MessageChannel } from 'node:worker_threads';

const dist = fileURLToPath(new URL('../dist/', import.meta.url));

// Load the unchanged CommonJS entrypoints with the APIs supplied by a
// desktop host. Use the real JSON-RPC ports, Wasm server and SDK archive.
// The packaged extension runs in its own process in tests/host/run.cjs.
function load(file, services, runtime = process) {
  const url = new URL('../src/' + file, import.meta.url);
  const entry = compileFunction(readFileSync(url, 'utf8'), ['require', 'module', '__dirname', 'process'], {
    filename: fileURLToPath(url),
  });
  const resolve = createRequire(url);
  const module = { exports: {} };
  entry(name => Object.hasOwn(services, name) ? services[name] : resolve(name), module, dist, runtime);
  return module.exports;
}

async function activate(t) {
  const commands = new Map();
  const states = new Set();
  const messages = new EventEmitter();
  const status = {};
  const log = { error: t.mock.fn() };
  const ui = { commands, messages, status, log, executed: [], notices: [] };
  const State = { Starting: 1, Running: 2, Stopped: 3 };
  class LanguageClient {
    constructor(_, __, connect, options) {
      ui.client = this;
      this.options = options;
      this.connect = connect;
      this.code2ProtocolConverter = { asTextDocumentIdentifier: doc => ({ uri: doc.uri.toString() }) };
    }
    onDidChangeState(listener) {
      states.add(listener);
      return { dispose: () => states.delete(listener) };
    }
    change(newState) {
      for (const fn of states) fn({ newState });
    }
    async start() {
      this.change(State.Starting);
      assert.equal(status.busy, true);
      const { reader, writer } = await this.connect();
      reader.listen(message => messages.emit('message', message));
      this.write = message => writer.write({ jsonrpc: '2.0', ...message });
      this.change(State.Running);
    }
    async stop() {
      await this.write({ method: 'exit' });
      this.change(State.Stopped);
      assert.match(status.text, /stopped/);
    }
    isRunning() { return !status.busy && status.severity === 0; }
    async sendRequest(method, params) {
      assert.equal(method, 'rattle/specifications');
      assert.equal(params.textDocument.uri, 'file:///token.rt');
      return ui.reply;
    }
    async dispose() { ui.disposed = true; }
  }
  class Worker extends EventEmitter {
    constructor(path, { workerData, transferList, execArgv }) {
      super();
      assert.equal(path, join(dist, 'worker.js'));
      assert.deepEqual(execArgv, []);
      this.port = workerData.port;
      assert.equal(transferList[0], this.port);
      this.port.once('close', () => this.emit('exit', 0));
      load('worker.js', { 'node:worker_threads': { workerData } });
      ui.worker = this;
      t.after(() => this.port.close());
    }
    terminate() { this.port.close(); }
  }
  const subscribe = () => ({ dispose() {} });
  const context = {
    subscriptions: [],
    asAbsolutePath: path => fileURLToPath(new URL('../' + path, import.meta.url)),
  };
  const vscode = ui.api = {
    languages: { createLanguageStatusItem: () => status },
    LanguageStatusSeverity: { Information: 0, Warning: 1 },
    DecorationRangeBehavior: { ClosedClosed: 0 },
    ThemeColor: class {},
    FileSystemError: { FileNotFound: () => new Error('unknown SDK source') },
    commands: {
      registerCommand: (name, call) => { commands.set(name, call); return subscribe(); },
      executeCommand: (...args) => ui.executed.push(args),
    },
    window: {
      createOutputChannel: name => name.includes('Language') ? log : {},
      createTextEditorDecorationType: subscribe,
      visibleTextEditors: [],
      setStatusBarMessage: message => ui.notices.push(message),
      onDidChangeTextEditorSelection: subscribe, onDidChangeVisibleTextEditors: subscribe,
    },
    workspace: {
      textDocuments: [], isTrusted: true,
      registerTextDocumentContentProvider(scheme, provider) {
        assert.equal(scheme, 'rattle-sdk');
        ui.provider = provider;
        return subscribe();
      },
      onDidChangeTextDocument: subscribe, onDidCloseTextDocument: subscribe, onDidChangeConfiguration: subscribe,
    },
  };
  const ext = load('extension.js', {
    vscode, 'vscode-languageclient': { LanguageClient, State },
    'node:worker_threads': { Worker, MessageChannel },
  });
  t.after(async () => {
    await ext.deactivate();
    for (const item of context.subscriptions) item.dispose?.();
    assert.equal(ui.disposed, true);
  });
  await ext.activate(context);
  ui.command = name => commands.get('rattle.' + name)();
  ui.document = {
    languageId: 'rattle', uri: { scheme: 'file', fsPath: '/token.rt', toString: () => 'file:///token.rt' },
    version: 3,
  };
  return ui;
}

test('a desktop session with no PATH checks only the platform plugin path', async () => {
  for (const [platform, name] of [['win32', 'rattle-soroban.exe'], ['darwin', 'rattle-soroban']]) {
    const seen = [];
    const { findCompiler } = load('verify.js', {
      'node:os': { homedir: () => dist },
      'node:fs/promises': {
        access: async path => { seen.push(path); throw new Error('not installed'); },
      },
    }, { env: {}, platform });
    assert.equal(await findCompiler(), undefined);
    assert.deepEqual(seen, [join(dist, '.local', 'bin', name)]);
  }
});

test('the extension forwards current diagnostics, reports worker failures and restarts cleanly', async t => {
  const ui = await activate(t);
  assert.match(ui.status.detail, /formal proofs/);
  const request = async message => {
    const reply = once(ui.messages, 'message', { signal: AbortSignal.timeout(5000) });
    await ui.client.write(message);
    return (await reply)[0];
  };
  const initialize = () => request({ id: 1, method: 'initialize', params: { capabilities: {} } });
  assert.equal((await initialize()).result.capabilities.hoverProvider, true);
  await ui.client.write({ method: 'initialized', params: {} });
  const uri = ui.document.uri.toString();
  const publish = (name, version) => ui.worker.port.postMessage({
    method: 'textDocument/publishDiagnostics', params: { uri: name, version, diagnostics: [] },
  });
  ui.api.workspace.textDocuments.push(ui.document);
  const reply = once(ui.messages, 'message', { signal: AbortSignal.timeout(5000) });
  publish('file:///closed.rt', 3);
  publish(uri, 2);
  publish(uri, 3);
  const [accepted] = await reply;
  assert.equal(accepted.params.uri, uri);
  assert.equal(accepted.params.version, 3);
  const error = new Error('worker unavailable');
  ui.worker.emit('error', error);
  assert.deepEqual(ui.log.error.mock.calls[0].arguments, ['Language server worker failed', error]);
  const old = ui.worker;
  const stopped = once(old, 'exit', { signal: AbortSignal.timeout(5000) });
  await ui.command('restartServer');
  await stopped;
  assert.notEqual(ui.worker, old);
  assert.equal((await initialize()).id, 1);
});

test('only trusted .rt files offer proofs and the SDK provider resolves packaged keys', async t => {
  const { api, client, document, provider, commands } = await activate(t);
  for (const name of ['verify', 'verifyFunction', 'compare', 'explain']) assert.ok(commands.has('rattle.' + name));
  const lenses = (doc = document) => client.options.middleware.provideCodeLenses(doc, {}, () => ['proof']);
  assert.deepEqual(lenses(), ['proof']);
  assert.deepEqual(lenses({ uri: { scheme: 'file', fsPath: '/other.rs' } }), []);
  assert.deepEqual(lenses({ uri: { scheme: 'untitled' } }), []);
  api.workspace.isTrusted = false;
  assert.deepEqual(lenses(), []);
  const location = client.options.initializationOptions.sdkLocations['Address.require_auth'];
  const path = new URL(location.uri).pathname;
  const source = uri => provider.provideTextDocumentContent(uri);
  assert.match(await source({ path }), /pub fn require_auth\(/);
  for (const uri of [{ path, query: 'rev=1' }, { path, authority: 'other' }, { path: '/unlisted' }]) {
    await assert.rejects(source(uri), /unknown SDK source/);
  }
});

test('folds require a matching file revision and a single cursor in a specification', async t => {
  const ui = await activate(t);
  const { api, document, command, executed, notices } = ui;
  await command('foldSpecifications');
  const editor = api.window.activeTextEditor = { document, selection: { active: { line: 4 } }, selections: [{}] };
  ui.reply = { version: 2, lines: [1], blocks: [[2, 5]] };
  await command('foldSpecifications');
  ui.reply.version = 3;
  const stale = command('foldSpecifications');
  api.window.activeTextEditor = undefined;
  await stale;
  api.window.activeTextEditor = editor;
  assert.deepEqual(executed, []);
  await command('toggleConditions');
  await command('foldSpecifications');
  await command('unfoldSpecifications');
  const options = { levels: 1, direction: 'up', selectionLines: [1] };
  assert.deepEqual(executed, [['editor.toggleFold'], ['editor.fold', options], ['editor.unfold', options]]);
  editor.selection.active.line = 8;
  await command('toggleConditions');
  assert.match(notices.pop(), /cursor/);
  ui.reply.lines = [];
  await command('foldSpecifications');
  assert.match(notices.pop(), /No multi-line/);
  assert.equal(executed.length, 3);
});
