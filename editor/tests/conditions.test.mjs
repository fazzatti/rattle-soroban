import { test } from 'node:test';
import assert from 'node:assert/strict';
import { decorations, registerConditions } from '../src/conditions.js';

const hints = [
  { header: [0, 0], start: 1, end: 1, text: 'May read only COUNT from instance storage' },
  { header: [0, 0], start: 2, end: 4, text: 'x must be greater than 3 and at most 7' },
];

function pane(line, doc = {
  version: 1,
  languageId: 'rattle',
  lineAt(line) {
    return { range: { end: { line, character: 30 }, with: (start, end) => ({ start, end }) } };
  },
}) {
  return {
    document: doc,
    selection: { active: { line } },
    setDecorations(type, options) {
      this.shown = options;
      this.style = type;
    },
  };
}

test('active mode attaches one light explanation at the end of the condition', () => {
  const [option] = decorations(pane(1), hints, 'active');
  assert.deepEqual(option.range.start, { line: 1, character: 30 });
  assert.deepEqual(option.range.end, option.range.start);
  assert.equal(option.renderOptions.after.contentText, hints[0].text);
});

test('moving within a multiline rule keeps its hint after the closing brace', () => {
  const items = decorations(pane(3), hints, 'active');
  assert.equal(items.length, 1);
  assert.equal(items[0].range.start.line, 4);
  assert.equal(items[0].renderOptions.after.contentText, hints[1].text);
});

test('active mode leaves the method body alone', () => {
  assert.deepEqual(decorations(pane(6), hints, 'active'), []);
});

test('all mode explains both conditions without moving the cursor', () => {
  const editor = pane(6);
  const items = decorations(editor, hints, 'all');
  assert.deepEqual(items.map(i => i.range.start.line), [1, 4]);
  assert.equal(editor.selection.active.line, 6);
});

test('off mode does not attach text even on an active rule', () => {
  assert.deepEqual(decorations(pane(2), hints, 'off'), []);
});

function setup(t, warn = assert.fail) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const context = { subscriptions: [] };
  const editor = pane(1);
  const changes = {};
  const requests = [];
  const config = { setting: 'active', get() { return this.setting; } };
  const on = event => callback => {
    changes[event] = callback;
    return { dispose() {} };
  };
  const window = {
    visibleTextEditors: [editor],
    createTextEditorDecorationType: options => ({ ...options, dispose() {} }),
    onDidChangeTextEditorSelection: on('selection'),
    onDidChangeVisibleTextEditors: on('visible'),
  };
  const workspace = {
    getConfiguration: () => config,
    onDidChangeTextDocument: on('edit'),
    onDidCloseTextDocument: on('close'),
    onDidChangeConfiguration: on('configuration'),
  };
  const client = {
    isRunning: () => true,
    code2ProtocolConverter: { asTextDocumentIdentifier: () => ({ uri: 'file:///test.rt' }) },
    onDidChangeState: on('state'),
    sendRequest(method) {
      assert.equal(method, 'rattle/specifications');
      return new Promise(resolve => requests.push(resolve));
    },
  };
  const api = {
    window, workspace, DecorationRangeBehavior: { ClosedClosed: 0 },
    ThemeColor: class { constructor(id) { this.id = id; } },
  };
  registerConditions(context, api, client, { warn });
  t.after(() => context.subscriptions.forEach(d => d.dispose()));
  return { window, editor, changes, config, client, requests };
}

test('a hidden contract drops pending diagnostics and only the current failure is logged', async t => {
  const log = [];
  const { editor, window, changes, client } = setup(t, (...args) => log.push(args));
  const error = new Error('worker stopped');
  client.sendRequest = async () => { throw error; };
  t.mock.timers.tick(200);
  window.visibleTextEditors = [];
  changes.visible();
  await Promise.resolve();
  assert.deepEqual(log, []);
  window.visibleTextEditors = [editor];
  changes.visible();
  t.mock.timers.tick(200);
  await Promise.resolve();
  assert.deepEqual(log, [['Could not load condition hints', error]]);
  assert.deepEqual(editor.shown, []);
});

test('moving to another language or closing a pending buffer never requests hints', t => {
  const { editor, changes, requests } = setup(t);
  changes.selection({ textEditor: { document: { languageId: 'rust' } } });
  editor.document.isClosed = true;
  t.mock.timers.tick(200);
  assert.deepEqual(requests, []);
});

test('caret movement reuses the checked buffer and theme color without a new request', async t => {
  const { editor, requests, changes } = setup(t);
  t.mock.timers.tick(200);
  requests[0]({ version: 1, hints });
  await Promise.resolve();
  assert.equal(editor.shown.length, 1);
  assert.equal(editor.style.after.color.id, 'editorCodeLens.foreground');
  editor.selection.active.line = 2;
  changes.selection({ textEditor: editor });
  assert.equal(editor.shown[0].range.start.line, 4);
  t.mock.timers.tick(300);
  assert.equal(requests.length, 1);
});

test('an older worker response cannot restore hints after a new edit', async t => {
  const { editor, requests, changes } = setup(t);
  t.mock.timers.tick(200);
  editor.document.version = 2;
  changes.edit(editor);
  t.mock.timers.tick(200);
  requests[1]({ version: 2, hints: [{ header: [0, 0], start: 1, end: 1, text: 'A new rule' }] });
  await Promise.resolve();
  requests[0]({ version: 1, hints });
  await Promise.resolve();
  assert.equal(editor.shown[0].renderOptions.after.contentText, 'A new rule');
});

test('old text clears immediately on edit, including when the server returns a stale version', async t => {
  const { editor, requests, changes } = setup(t);
  t.mock.timers.tick(200);
  requests[0]({ version: 1, hints });
  await Promise.resolve();
  editor.document.version = 2;
  changes.edit(editor);
  assert.deepEqual(editor.shown, []);
  t.mock.timers.tick(200);
  requests[1]({ version: 1, hints });
  await Promise.resolve();
  assert.deepEqual(editor.shown, []);
});

test('two visible views of one file show independent hints with one request', async t => {
  const { editor, window, requests, changes } = setup(t);
  const second = pane(3, editor.document);
  window.visibleTextEditors.push(second);
  changes.visible();
  t.mock.timers.tick(200);
  assert.equal(requests.length, 1);
  requests[0]({ version: 1, hints });
  await Promise.resolve();
  assert.equal(editor.shown[0].range.start.line, 1);
  assert.equal(second.shown[0].range.start.line, 4);
});

test('changing the setting updates the open editor and switching it off clears the hints', async t => {
  const { editor, config, requests, changes } = setup(t);
  t.mock.timers.tick(200);
  requests[0]({ version: 1, hints });
  await Promise.resolve();
  const event = { affectsConfiguration: key => key === 'rattle.conditionHints' };
  config.setting = 'all';
  changes.configuration(event);
  assert.equal(editor.shown.length, 2);
  config.setting = 'off';
  changes.configuration(event);
  assert.deepEqual(editor.shown, []);
  t.mock.timers.tick(200);
  assert.equal(requests.length, 1);
});

test('closing a document cancels its pending hint request', t => {
  const { editor, requests, changes } = setup(t);
  changes.close(editor.document);
  t.mock.timers.tick(200);
  assert.equal(requests.length, 0);
});

test('a language server restart invalidates cached hints before asking for the open buffer again', async t => {
  const { editor, requests, client, changes } = setup(t);
  t.mock.timers.tick(200);
  requests[0]({ version: 1, hints });
  await Promise.resolve();
  client.isRunning = () => false;
  changes.state();
  assert.deepEqual(editor.shown, []);
  client.isRunning = () => true;
  changes.state();
  t.mock.timers.tick(200);
  assert.equal(requests.length, 2);
});

test('a function header reveals each rule on its own final line', () => {
  const items = decorations(pane(0), hints, 'active');
  assert.deepEqual(items.map(item => item.range.end.line), [1, 4]);
  assert.equal(items[0].renderOptions.after.contentText, hints[0].text);
  assert.equal(items[1].renderOptions.after.contentText, hints[1].text);
});

test('a group parameter selects only the rules belonging to that group', () => {
  const rules = [
    ...hints,
    { header: [7, 9], start: 10, end: 10, text: 'No storage changes allowed' },
    { header: [7, 9], start: 11, end: 12, text: 'Must return x' },
    { header: [14, 14], start: 15, end: 15, text: 'Applies 2 conditions with x = amount' },
  ];
  const items = decorations(pane(8), rules, 'active');
  assert.deepEqual(items.map(item => item.range.end.line), [10, 12]);
});

test('off mode hides every explanation on a definition', () => {
  assert.deepEqual(decorations(pane(0), hints, 'off'), []);
});

test('all mode still includes other declarations at a function header', () => {
  const other = { header: [7, 7], start: 8, end: 8, text: 'No storage reads allowed' };
  const result = decorations(pane(0), [...hints, other], 'all');
  assert.deepEqual(result.map(item => item.range.end.line), [1, 4, 8]);
});

test('moving from the header to a rule and then the body updates the same cached hints', async t => {
  const { editor, requests, changes } = setup(t);
  editor.selection.active.line = 0;
  t.mock.timers.tick(200);
  requests[0]({ version: 1, hints });
  await Promise.resolve();
  assert.deepEqual(editor.shown.map(item => item.range.end.line), [1, 4]);
  editor.selection.active.line = 1;
  changes.selection({ textEditor: editor });
  assert.deepEqual(editor.shown.map(item => item.range.end.line), [1]);
  editor.selection.active.line = 6;
  changes.selection({ textEditor: editor });
  assert.deepEqual(editor.shown, []);
  t.mock.timers.tick(300);
  assert.equal(requests.length, 1);
});

test('a header in one split editor does not expand the rule in another', async t => {
  const { editor, window, requests, changes } = setup(t);
  const second = pane(0, editor.document);
  window.visibleTextEditors.push(second);
  changes.visible();
  t.mock.timers.tick(200);
  requests[0]({ version: 1, hints });
  await Promise.resolve();
  assert.deepEqual(editor.shown.map(item => item.range.end.line), [1]);
  assert.deepEqual(second.shown.map(item => item.range.end.line), [1, 4]);
  assert.equal(requests.length, 1);
});
