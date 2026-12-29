const assert = require('node:assert/strict');
const { realpathSync } = require('node:fs');
const vscode = require('vscode');
const { commands, languages, workspace, window, Position, Range, Uri } = vscode;
const command = (name, ...args) => commands.executeCommand(name, ...args);
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

async function eventually(description, predicate) {
  const until = Date.now() + 12000;
  do {
    const result = await predicate();
    if (result) return result;
    await delay(75);
  } while (Date.now() < until);
  throw new Error(`Timed out waiting for ${description}`);
}

function position(document, word, offset = 0) {
  const index = document.getText().indexOf(word);
  assert.notEqual(index, -1, word);
  return document.positionAt(index + offset);
}

function diagnostics(document) {
  return languages.getDiagnostics(document.uri).filter(d => d.source === 'Rattle');
}

async function open(name) {
  const uri = Uri.joinPath(workspace.workspaceFolders[0].uri, name);
  const doc = await workspace.openTextDocument(uri);
  return window.showTextDocument(doc, { preview: false });
}

async function start() {
  const editor = await open('counter.rt');
  assert.equal(editor.document.languageId, 'rattle');
  const extension = vscode.extensions.getExtension('fazzatti.rattle-soroban');
  assert.ok(extension, 'installed VSIX');
  assert.ok(realpathSync(extension.extensionPath).startsWith(realpathSync(process.env.RATTLE_EXTENSIONS_DIR)));
  await eventually('activation on .rt', () => extension.isActive);
  assert.equal(extension.packageJSON.main, './dist/extension.js');
  assert.equal(extension.packageJSON.scripts, undefined);
  assert.equal(extension.packageJSON.devDependencies, undefined);
  assert.equal(extension.packageJSON.overrides, undefined);
  assert.equal(extension.packageJSON.files, undefined);
  assert.equal(extension.packageJSON.license, 'SEE LICENSE IN LICENSE.txt');
  const license = await workspace.fs.readFile(Uri.joinPath(extension.extensionUri, 'LICENSE.txt'));
  assert.match(Buffer.from(license).toString(), /^MIT License/);
  console.log('PASS  Installed manifest has no build hooks and points to the bundled MIT license');
  const rattle = extension.packageJSON.contributes.languages.find(lang => lang.id === editor.document.languageId);
  const dark = await workspace.fs.readFile(Uri.joinPath(extension.extensionUri, rattle.icon.dark));
  const light = await workspace.fs.readFile(Uri.joinPath(extension.extensionUri, rattle.icon.light));
  assert.match(Buffer.from(dark).toString(), /<svg\b/);
  assert.match(Buffer.from(light).toString(), /<svg\b/);
  assert.notDeepEqual(dark, light);
  const logo = await workspace.fs.readFile(Uri.joinPath(extension.extensionUri, extension.packageJSON.icon));
  assert.equal(Buffer.from(logo).subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
  console.log('PASS  Packaged extension logo and both language icons resolve from the .rt association');
  const symbols = await eventually('contract outline', async () => {
    const result = await command('vscode.executeDocumentSymbolProvider', editor.document.uri);
    return result?.length && result;
  });
  assert.ok(symbols.some(item => item.name === 'impl Counter' && item.children.length === 5));
  assert.deepEqual(diagnostics(editor.document), []);
  console.log('PASS  Installed VSIX, .rt activation and nested symbols');
  return editor;
}

async function navigation(document) {
  const { uri } = document;
  const key = position(document, 'instance[COUNT]', 10);
  const defs = await command('vscode.executeDefinitionProvider', uri, key);
  assert.equal(defs[0].range.start.line, position(document, 'const COUNT').line);
  const refs = await command('vscode.executeReferenceProvider', uri, key);
  assert.ok(refs.length >= 6);
  const hover = await command('vscode.executeHoverProvider', uri, position(document, 'requires_auth', 2));
  assert.ok(hover.some(item => item.contents.some(c => c.value?.includes('authorization'))));
  const method = await command('vscode.executeHoverProvider', uri, position(document, 'instance().get', 12));
  assert.ok(method.some(item => item.contents.some(c => c.value?.includes('Option<V>'))));
  console.log('PASS  Definition, references and hover for rules and SDK calls');
}

async function sdkDefinition(document, needle, offset, target) {
  const definitions = await command('vscode.executeDefinitionProvider', document.uri, position(document, needle, offset));
  assert.equal(definitions.length, 1, needle);
  const def = definitions[0];
  assert.equal(def.uri.scheme, 'rattle-sdk', needle);
  const rust = await workspace.openTextDocument(def.uri);
  assert.equal(rust.languageId, 'rust');
  assert.equal(rust.getText(def.range), target);
  return { doc: rust, line: rust.lineAt(def.range.start).text };
}

async function sourceNavigation(editor) {
  const { document } = editor;
  const env = await sdkDefinition(document, 'env: Env', 6, 'Env');
  assert.match(env.line, /pub struct Env/);
  const read = await sdkDefinition(document, 'instance().get', 12, 'get');
  assert.match(read.line, /pub fn get<K, V>/);
  const macro = await sdkDefinition(document, '#[contractevent', 7, 'contractevent');
  assert.match(macro.doc.uri.path, /soroban-sdk-macros-.*\/src\/lib\.rs$/);
  const constant = await sdkDefinition(document, 'symbol_short!', 4, 'symbol_short');
  assert.match(constant.line, /pub fn symbol_short/);
  const owner = await sdkDefinition(document, 'owner.require_auth', 9, 'require_auth');
  assert.match(owner.line, /pub fn require_auth/);
  const at = position(document, 'env.storage()', 5);
  editor.selection = new vscode.Selection(at, at);
  await command('editor.action.revealDefinition');
  await eventually('open Rust source at storage()', () => {
    const active = window.activeTextEditor;
    return active?.document.uri.scheme === 'rattle-sdk' &&
      active.document.lineAt(active.selection.active).text.includes('pub fn storage(');
  });
  await command('workbench.action.navigateBack');
  await eventually('return to the contract', () => window.activeTextEditor?.document === document);
  assert.equal(document.isDirty, false);
  console.log('PASS  Go to Definition and back for bundled SDK Rust, generated macros and inferred receivers');
  return window.activeTextEditor;
}

async function environmentHelp(document) {
  const { uri } = document;
  const binding = await command('vscode.executeHoverProvider', uri, position(document, 'env.storage()', 1));
  assert.ok(binding.some(item => item.contents.some(c => c.value?.includes('soroban_sdk::Env') &&
    c.value.includes('provides access to the environment'))), 'Env value hover');
  const annotation = await command('vscode.executeHoverProvider', uri, position(document, 'env: Env', 6));
  assert.ok(annotation.some(item => item.contents.some(c => c.value?.includes('pub struct Env') &&
    c.value.includes('struct.Env.html'))), 'Rust type reference');
  const method = await command('vscode.executeHoverProvider', uri, position(document, 'env.storage()', 6));
  assert.ok(method.some(item => item.contents.some(c => c.value?.includes('pub fn storage(&self) -> Storage') &&
    c.value.includes('accessing and updating persistent data'))), 'Rust method hover');
  const completions = await command('vscode.executeCompletionItemProvider', uri, position(document, 'env.storage()', 4), '.');
  const storage = completions.items.find(item => item.label.label === 'storage');
  assert.ok(storage, 'Storage suggestion has label details');
  assert.equal(storage.label.detail, '()');
  assert.equal(storage.label.description, 'Storage');
  assert.match(storage.detail, /pub fn storage\(&self\) -> Storage/);
  assert.match(storage.documentation.value, /accessing and updating persistent data/);
  assert.match(storage.documentation.value, /struct\.Env\.html#method\.storage/);
  console.log('PASS  Env binding, Rust type, method hover and inline completion details');
}

async function vaultHelp() {
  const { document } = await open('vault.rt');
  const { uri } = document;
  await eventually('vault symbols', async () => {
    const result = await command('vscode.executeDocumentSymbolProvider', uri);
    return result?.length;
  });
  assert.deepEqual(diagnostics(document), []);
  const hover = async (needle, offset) => {
    const values = await command('vscode.executeHoverProvider', uri, position(document, needle, offset));
    return values.flatMap(item => item.contents.map(c => c.value)).join('\n');
  };
  assert.match(await hover('supply: i128', 10), /signed 128-bit/);
  assert.match(await hover('#[contractevent', 4), /Declare a contract event/);
  assert.match(await hover('symbol_short!', 3), /nine characters/);
  assert.match(await hover('Some(value)', 6), /value: i128/);
  assert.match(await hover('old(Shares[account])', 6), /persistent Shares\[Address\]: i128/);
  assert.match(await hover('.balance(&env', 3), /pub fn balance\(&self, id: &Address\) -> i128/);
  assert.match(await hover('operator.require_auth()', 12), /authorized invocation/);
  assert.match(await hover('I256::from_i128', 8), /Widen a signed 128-bit integer/);
  const source = await sdkDefinition(document, '.balance(&env', 3, 'balance');
  assert.match(source.line, /fn balance\(env: Env, id: Address\) -> i128/);
  const client = await command('vscode.executeCompletionItemProvider', uri, position(document, '.balance(&env', 1), '.');
  const balance = client.items.find(item => item.label.label === 'balance');
  assert.equal(balance.label.detail, '(id: &Address)');
  assert.equal(balance.label.description, 'i128');
  assert.match(balance.documentation.value, /Returns the balance/);
  const sig = await command('vscode.executeSignatureHelpProvider', uri, position(document, 'from_i128(env, supply', 15), ',');
  assert.equal(sig.activeParameter, 1);
  assert.match(sig.signatures[0].label, /from_i128\(env: &Env, i: i128\)/);
  console.log('PASS  Vault primitives, macro, event, if let, storage, client, authorization and wide integers');
}

async function intellisense(document) {
  const sdk = await command('vscode.executeCompletionItemProvider', document.uri, position(document, 'storage.set', 8), '.');
  const names = sdk.items.map(item => item.label.label ?? item.label);
  assert.ok(names.includes('get') && names.includes('set') && !names.includes('require_auth'));
  const keys = await command('vscode.executeCompletionItemProvider', document.uri, position(document, 'instance[COUNT]', 9), '[');
  assert.ok(keys.items.some(item => item.label === 'GUARDED'));
  const events = await command('vscode.executeCompletionItemProvider', document.uri, position(document, 'emits { Increment', 8));
  assert.ok(events.items.some(item => item.label === 'Increment'));
  const signature = await command('vscode.executeSignatureHelpProvider', document.uri, position(document, '&COUNT, &next', 8), ',');
  assert.equal(signature.activeParameter, 1);
  assert.match(signature.signatures[0].label, /fn set/);
  assert.match(signature.signatures[0].documentation.value, /IntoVal<Env, Val>/);
  assert.match(signature.signatures[0].documentation.value, /modifies/);
  console.log('PASS  Inferred type, storage keys, event names and signature help');
}

async function folding(editor) {
  const header = position(editor.document, 'pub fn restricted_increment').line;
  const visible = line => editor.visibleRanges.some(r => r.start.line <= line && line <= r.end.line);
  const range = new Range(new Position(header, 0), new Position(header + 12, 0));
  editor.selection = new vscode.Selection(range.start, range.start);
  editor.revealRange(range, vscode.TextEditorRevealType.InCenter);
  await eventually('unfolded method', () => visible(header + 3) && visible(header + 10));
  const point = position(editor.document, 'requires_auth {', 2);
  editor.selection = new vscode.Selection(point, point);
  await command('rattle.toggleConditions');
  await eventually('single method conditions to collapse', () =>
    visible(header) && !visible(header + 3) && visible(header + 10));
  editor.selection = new vscode.Selection(range.start, range.start);
  await command('rattle.toggleConditions');
  await eventually('single method conditions to open', () => visible(header + 3));
  await command('rattle.foldSpecifications');
  await eventually('only the verification clauses to collapse', () =>
    visible(header) && !visible(header + 3) && visible(header + 10));
  await command('rattle.unfoldSpecifications');
  await eventually('verification clauses to expand', () => visible(header + 3));
  console.log('PASS  Fold and unfold the eight rules, keeping the implementation visible');
}

async function conditionGroups() {
  const editor = await open('counter.rt');
  const document = editor.document;
  const { uri } = document;
  const config = workspace.getConfiguration('rattle', document);
  assert.equal(config.get('conditionHints'), 'active');
  const start = position(document, 'conditions read_count');
  const application = position(document, 'read_count(GUARDED)', 2);
  const hover = await eventually('group hover with an argument binding', async () => {
    const list = await command('vscode.executeHoverProvider', uri, application);
    return list.find(h => h.contents.some(c => c.value?.includes('key = GUARDED')));
  });
  assert.ok(hover.contents.some(c => c.value?.includes('ensures { result == old(instance[key]).unwrap_or(0) }')));
  const defs = await command('vscode.executeDefinitionProvider', uri, application);
  assert.equal(defs[0].range.start.line, start.line);
  const signature = await command('vscode.executeSignatureHelpProvider', uri, position(document, 'read_count(GUARDED)', 12), '(');
  assert.match(signature.signatures[0].label, /read_count\(key: Symbol\)/);
  const choices = await command('vscode.executeCompletionItemProvider', uri, position(document, 'apply { read_count(COUNT)', 8));
  assert.ok(choices.items.some(item => item.label === 'read_count'));
  const explanation = await command('vscode.executeHoverProvider', uri, position(document, 'reads {', 1));
  assert.ok(explanation.some(h => h.contents.some(c => c.value?.includes('May read only key from instance storage'))));
  assert.deepEqual(diagnostics(document), []);
  const visible = line => editor.visibleRanges.some(r => r.start.line <= line && line <= r.end.line);
  const target = new Range(start, start.translate(5, 0));
  editor.selection = new vscode.Selection(start, start);
  editor.revealRange(target, vscode.TextEditorRevealType.InCenter);
  await eventually('group definition before collapse', () => visible(start.line + 2));
  await command('rattle.toggleConditions');
  await eventually('group definition to collapse', () => visible(start.line) && !visible(start.line + 2));
  await command('rattle.toggleConditions');
  await eventually('group definition to reopen', () => visible(start.line + 2));
  assert.equal(document.isDirty, false);
  console.log('PASS  Group completion, argument help, definitions, plain-language hints and individual folding');
}

async function liveEdit(editor) {
  const doc = editor.document;
  const start = position(doc, 'next\n    }');
  const range = new Range(start, start.translate(0, 4));
  assert.equal(await editor.edit(edit => edit.replace(range, 'false')), true);
  assert.equal(doc.isDirty, true);
  const error = await eventually('unsaved type mismatch', () => diagnostics(doc)[0]);
  assert.equal(error.range.start.line, start.line);
  assert.match(error.message, /expected U32, got Bool/);
  assert.equal(await command('rattle.verify'), 'unavailable');
  await editor.edit(edit => edit.replace(new Range(start, start.translate(0, 5)), 'next'));
  await eventually('diagnostics to clear', () => diagnostics(doc).length === 0);
  await doc.save();
  console.log('PASS  Unsaved type diagnostics, stale verification guard and recovery');
}

async function snippet() {
  const doc = await workspace.openTextDocument({ language: 'rattle', content: '' });
  await window.showTextDocument(doc);
  await command('editor.action.insertSnippet', { langId: 'rattle', name: 'Soroban contract' });
  assert.match(doc.getText(), /impl HelloWorld/);
  assert.match(doc.getText(), /ensures \{ result == "Hello, World!" \}/);
  const outline = await command('vscode.executeDocumentSymbolProvider', doc.uri);
  assert.ok(outline.some(item => item.name === 'impl HelloWorld'));
  assert.deepEqual(diagnostics(doc), []);
  const source = doc.getText();
  await command('workbench.action.revertAndCloseActiveEditor');
  console.log('PASS  Starter snippet and analysis of an untitled buffer');
  if (process.env.RATTLE_TEST_COMPILER) {
    const uri = Uri.joinPath(workspace.workspaceFolders[0].uri, 'hello.rt');
    await workspace.fs.writeFile(uri, Buffer.from(source));
    await open('hello.rt');
    assert.equal(await command('rattle.verify'), 'verified');
    console.log('PASS  Real verification of the contract created from the snippet');
  }
}

async function restart() {
  const { document } = await open('counter.rt');
  await command('rattle.restartServer');
  await eventually('outline after restart', async () => {
    const items = await command('vscode.executeDocumentSymbolProvider', document.uri);
    return items?.some(item => item.name === 'impl Counter');
  });
  console.log('PASS  Server restart resynchronizes open documents');
}

async function verificationLenses() {
  const { document } = await open('counter.rt');
  const links = await eventually('Verify links on checked methods', async () => {
    const items = await command('vscode.executeCodeLensProvider', document.uri);
    const actions = items?.filter(item => item.command?.command === 'rattle.verifyFunction');
    return actions?.length === 5 && actions;
  });
  const link = links.find(item => item.command.title === 'Verify increment');
  assert.equal(document.getText(link.range), 'increment');
  const [target] = link.command.arguments;
  assert.equal(target.name, 'increment');
  assert.equal(await command('rattle.verifyFunction', { ...target, version: target.version - 1 }), 'unavailable');
  assert.equal(await command('rattle.verifyFunction'), 'unavailable');
  await open('wrong.rt');
  assert.equal(await command('rattle.verifyFunction', target), 'unavailable');
  console.log('PASS  Per-function actions, stale link and wrong file guards');
}

async function verificationReport(expected) {
  const text = await eventually('themed verification output', () => {
    const channel = workspace.textDocuments.find(doc => doc.languageId === 'rattle-verification');
    const content = channel?.getText();
    return content?.includes(expected) && content;
  });
  assert.ok(!text.includes('\x1b'), 'the output channel must copy as plain text');
  return text;
}

async function proofs() {
  if (!process.env.RATTLE_TEST_COMPILER) return;
  const counter = await open('counter.rt');
  assert.equal(await command('rattle.verify'), 'verified');
  assert.equal(counter.document.isDirty, false);
  const report = await verificationReport('All functions verified.');
  assert.equal(await command('rattle.explain'), 'verified');
  const scope = await verificationReport('Proof scope');
  assert.match(scope, /Expanded obligations/);
  assert.ok(report.includes('read_count(COUNT) applied') && report.includes('read_count(GUARDED) applied'));
  assert.ok(await counter.edit(edit => edit.insert(new Position(0, 0), '// pending change\n')));
  const invalidated = await verificationReport('The previous result is out of date.');
  assert.doesNotMatch(invalidated, /All functions verified|Proof scope/);
  await command('undo');
  assert.equal(counter.document.isDirty, false);
  console.log('PASS  Editing a verified buffer clears the previous result immediately');
  const wrong = await open('wrong.rt');
  await eventually('well-typed negative example', async () => {
    const items = await command('vscode.executeDocumentSymbolProvider', wrong.document.uri);
    return items?.length;
  });
  assert.deepEqual(diagnostics(wrong.document), []);
  assert.equal(await command('rattle.verify'), 'failed');
  const uri = Uri.joinPath(workspace.workspaceFolders[0].uri, 'mixed.rt');
  await workspace.fs.writeFile(uri, Buffer.from(`#![dialect(Rust)] #![soroban]
fn helper(x:u32) -> u32 { x }
#[contract] pub fn passing(x:u32) -> u32 ensures { result == x } { helper(x) }
#[contract] pub fn failing(x:u32) -> u32 ensures { result > x } { x }`));
  const { document } = await open('mixed.rt');
  const actions = await eventually('two public verification actions', async () => {
    const items = await command('vscode.executeCodeLensProvider', document.uri);
    return items?.length === 2 && items.map(item => item.command);
  });
  const pass = actions.find(item => item.title === 'Verify passing');
  const fail = actions.find(item => item.title === 'Verify failing');
  assert.equal(await command(pass.command, ...pass.arguments), 'verified');
  const good = await verificationReport('Verification complete for passing.');
  assert.match(good, /✓ L3\s+ensures/);
  assert.doesNotMatch(good, /All functions verified\./);
  assert.equal(await command(fail.command, ...fail.arguments), 'failed');
  const rejected = await verificationReport('Verification stopped.');
  assert.match(rejected, /✗ L4\s+ensures/);
  assert.doesNotMatch(rejected, /✓|Verification complete for passing\./);
  assert.equal(await command('rattle.verify'), 'failed');
  const whole = await verificationReport('Line 4');
  assert.match(whole, /✗ failing\s+Verification failed/);
  assert.doesNotMatch(whole, /✗ L4/);
  console.log('PASS  Themed output distinguishes focused pass, focused failure and whole-contract failure');
  console.log('PASS  CodeLens checks one method and its helper even beside a failing export');
  const files = await workspace.findFiles('**/*.wasm');
  assert.deepEqual(files, []);
  console.log('PASS  Actual verifier checked both getter bindings and rejected wrong-increment without emitting Wasm');
}

exports.run = async function run() {
  console.log(`Testing packaged Rattle on VS Code ${vscode.version}`);
  const editor = await start();
  await navigation(editor.document);
  await environmentHelp(editor.document);
  await intellisense(editor.document);
  const returned = await sourceNavigation(editor);
  await folding(returned);
  await liveEdit(returned);
  await conditionGroups();
  await vaultHelp();
  await snippet();
  await restart();
  await verificationLenses();
  await proofs();
};
