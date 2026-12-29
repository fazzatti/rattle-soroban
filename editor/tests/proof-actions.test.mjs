import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import compiler from '../src/verify.js';
import { registerVerification } from '../src/proof-actions.js';

// Drive the same registered commands as VS Code. Keep the real file picker
// and compiler process outside this fixture so edit races are deterministic.
function session(t) {
  const doc = {
    languageId: 'rattle', version: 5, isDirty: false,
    uri: { scheme: 'file', fsPath: '/token.rt', toString: () => 'file:///token.rt' },
  };
  const commands = new Map();
  const ui = {
    doc, text: '', messages: [], disposals: 0,
    send: (name, ...args) => commands.get('rattle.' + name)(...args),
    edit() {
      doc.version++;
      this.changed({ document: doc, contentChanges: [{}] });
    },
  };
  const output = {
    append: chunk => { ui.text += chunk; },
    appendLine: line => { ui.text += line + '\n'; },
    clear: () => { ui.text = ''; },
    show: keepFocus => assert.ok(keepFocus),
  };
  const notice = async message => { ui.messages.push(message); return ui.choice; };
  const vscode = {
    commands: { registerCommand: (name, fn) => commands.set(name, fn) },
    workspace: {
      isTrusted: true,
      getConfiguration: () => ({ get: () => process.execPath }),
      onDidChangeTextDocument: fn => { ui.changed = fn; },
      onDidCloseTextDocument: fn => { ui.close = fn; },
    },
    window: {
      activeTextEditor: { document: doc },
      showWarningMessage: notice, showErrorMessage: notice, showInformationMessage: notice,
      showOpenDialog: async options => { assert.equal(options.canSelectMany, false); return ui.selected; },
      withProgress: ({ title }, fn) => {
        ui.title = title;
        return fn({}, { onCancellationRequested: cancel => {
          ui.cancel = cancel;
          return { dispose() { ui.disposals++; } };
        } });
      },
    },
    ProgressLocation: { Notification: 1 },
    env: { openExternal: uri => { ui.opened = uri; } },
    Uri: { parse: value => new URL(value) },
  };
  ui.stop = registerVerification({ subscriptions: [] }, vscode, output);
  ui.launch = t.mock.method(compiler, 'verify', async (binary, source, write) => {
    assert.equal(binary, process.execPath);
    assert.equal(source, doc.uri.fsPath);
    write('verified');
    return 0;
  });
  return ui;
}

test('selected receipt binds profile and optimization, with a fresh check after the dialog', async t => {
  const ui = session(t);
  assert.equal(await ui.send('compare'), 'cancelled');
  ui.selected = [{ scheme: 'untitled' }];
  assert.equal(await ui.send('compare'), 'unavailable');
  assert.match(ui.messages.pop(), /local receipt/);
  const folder = await mkdtemp(join(tmpdir(), 'proof review '));
  t.after(() => rm(folder, { recursive: true, force: true }));
  const path = join(folder, 'receipt.json');
  ui.selected = [{ scheme: 'file', fsPath: path }];
  await writeFile(path, 'invalid');
  assert.equal(await ui.send('compare'), 'unavailable');
  assert.equal(ui.launch.mock.callCount(), 0);
  await writeFile(path, JSON.stringify({ inventory: { profile: 'sep41@0.5.2', optimization: 'memory' } }));
  const pending = ui.send('compare');
  ui.edit();
  assert.equal(await pending, 'stale');
  assert.equal(ui.launch.mock.callCount(), 0);
  assert.equal(await ui.send('compare'), 'verified');
  const args = ui.launch.mock.calls[0].arguments;
  assert.deepEqual(args.slice(4), [undefined, true, { path, profile: 'sep41@0.5.2', goal: 'memory' }]);
  assert.equal(ui.text, 'verified');
});

test('only a change to the saved document or closing it invalidates the last result', async t => {
  const ui = session(t);
  assert.equal(await ui.send('explain'), 'verified');
  assert.equal(ui.launch.mock.calls[0].arguments[5], true);
  ui.changed({ document: ui.doc, contentChanges: [] });
  ui.changed({ document: {}, contentChanges: [{}] });
  assert.equal(ui.text, 'verified');
  ui.edit();
  assert.match(ui.text, /out of date/);
  assert.equal(await ui.send('verify'), 'verified');
  ui.close(ui.doc);
  assert.match(ui.text, /out of date/);
  assert.equal(ui.disposals, 2);
});

test('versioned function actions refuse missing or stale targets and report a failed check', async t => {
  const ui = session(t);
  const target = { name: 'send', uri: ui.doc.uri.toString(), version: ui.doc.version };
  assert.equal(await ui.send('verifyFunction'), 'unavailable');
  assert.equal(await ui.send('verifyFunction', { ...target, version: 4 }), 'unavailable');
  ui.doc.isDirty = true;
  assert.equal(await ui.send('verify'), 'unavailable');
  ui.doc.isDirty = false;
  assert.equal(ui.launch.mock.callCount(), 0);
  ui.launch.mock.mockImplementation(async () => 1);
  assert.equal(await ui.send('verifyFunction', target), 'failed');
  assert.equal(ui.launch.mock.calls[0].arguments[4], target.name);
  assert.match(ui.title, /send in token.rt/);
  assert.match(ui.messages.pop(), /Verification failed/);
});

test('a late result after an edit cannot restore green output or run a second proof', async t => {
  const ui = session(t);
  ui.launch.mock.mockImplementation(async (_, __, write) => {
    write('initial');
    assert.equal(await ui.send('verify'), 'unavailable');
    assert.match(ui.messages.pop(), /already running/);
    ui.edit();
    write('late success');
    assert.doesNotMatch(ui.text, /initial|late/);
    return 0;
  });
  assert.equal(await ui.send('verify'), 'stale');
  assert.match(ui.text, /changed during verification/);
  assert.equal(ui.disposals, 1);
});

test('both cancellation and deactivation stop only the running proof and clear partial output', async t => {
  const ui = session(t);
  for (const method of ['cancel', 'stop']) {
    ui.launch.mock.mockImplementation(async (_, __, write, signal) => {
      write('partly verified');
      ui[method]();
      signal.throwIfAborted();
    });
    assert.equal(await ui.send('verify'), 'cancelled');
    assert.equal(ui.text.trim(), 'Verification cancelled.');
  }
  ui.stop();
  assert.equal(ui.disposals, 2);
});

test('a successful close after cancellation cannot present a proof or stream more output', async t => {
  const ui = session(t);
  ui.launch.mock.mockImplementation(async (_, __, write) => {
    ui.cancel();
    write('late success');
    assert.equal(ui.text, '');
    return 0;
  });
  assert.equal(await ui.send('verify'), 'cancelled');
  assert.equal(ui.text.trim(), 'Verification cancelled.');
  assert.deepEqual(ui.messages, []);
  ui.edit();
  assert.equal(ui.text.trim(), 'Verification cancelled.');
});

test('deactivation during compiler discovery prevents a late launch', async t => {
  const ui = session(t);
  t.mock.method(compiler, 'findCompiler', async () => {
    ui.stop();
    return process.execPath;
  });
  assert.equal(await ui.send('verify'), 'cancelled');
  assert.equal(ui.launch.mock.callCount(), 0);
});

test('a failed start clears partial output and releases the active command', async t => {
  const ui = session(t);
  ui.launch.mock.mockImplementationOnce(async (_, __, write) => {
    write('partial result');
    throw new Error('compiler missing');
  });
  assert.equal(await ui.send('explain'), 'unavailable');
  assert.match(ui.messages.pop(), /compiler missing/);
  assert.equal(ui.text, '');
  assert.equal(await ui.send('explain'), 'verified');
});

test('a missing compiler offers a guide only on explicit selection', async t => {
  const ui = session(t);
  t.mock.method(compiler, 'findCompiler', async () => undefined);
  assert.equal(await ui.send('verify'), 'unavailable');
  assert.equal(ui.opened, undefined);
  ui.choice = 'Installation guide';
  assert.equal(await ui.send('verify'), 'unavailable');
  assert.equal(ui.opened.hostname, 'github.com');
  assert.equal(ui.launch.mock.callCount(), 0);
});
