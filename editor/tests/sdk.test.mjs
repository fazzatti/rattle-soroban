import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const file = path => readFile(new URL(path, import.meta.url), 'utf8');
const { version, types } = JSON.parse(await file('../server/src/sdk.json'));

test('the offline Rust reference matches the SDK used for parity tests', async () => {
  const lock = await file('../../compiler/tests/parity/Cargo.lock');
  assert.equal(version, lock.match(/name = "soroban-sdk"\nversion = "([^"]+)"/)[1]);
  const notices = await file('../dist/THIRD_PARTY_NOTICES.txt');
  assert.ok(notices.includes(`API documentation adapted from soroban-sdk ${version}`));
});

test('a method with no rustdoc block never inherits the next method’s description', () => {
  assert.equal(types.Instance.methods.set.editorNote, true);
  assert.match(types.Instance.methods.set.docs, /Store the value/);
  assert.notEqual(types.Instance.methods.set.docs, types.Instance.methods.get.docs);
  assert.match(types.Instance.methods.set.bounds, /IntoVal<Env, Val>/);
  assert.match(types.Instance.docs, /persistent data/);
});

test('the offline reference contains public declaration data and no embedded HTML or executable links', () => {
  const entries = Object.values(types);
  assert.ok(entries.every(t => /^soroban_sdk(::\w+)+$/.test(t.path)));
  assert.ok(entries.every(t => !t.page || /^(?:\w+\/)*(?:enum|struct|trait)\.\w+\.html$/.test(t.page)));
  const symbols = entries.flatMap(t => [t, ...Object.values(t.methods), ...Object.values(t.variants ?? {}), ...Object.values(t.fields ?? {})]);
  assert.ok(symbols.every(s => !s.source || /^(?:\w+\/)*\w+\.rs#L\d+(?:-L\d+)?$/.test(s.source)));
  assert.doesNotMatch(symbols.map(s => s.docs).join('\n'), /<a |<\/?\w+ |(?:file|command|javascript):|\]\(/i);
});

test('the source link for the environment and its storage accessor target the Rust SDK', () => {
  assert.match(types.Env.source, /^env\.rs#L\d+/);
  assert.match(types.Env.methods.storage.source, /^env\.rs#L\d+/);
  assert.notEqual(types.Env.source, types.Env.methods.storage.source);
});

test('every supported method has its own Rust declaration and an explanation', () => {
  const methods = Object.values(types).flatMap(t => Object.values(t.methods));
  assert.ok(methods.every(m => m.signature && m.docs.trim().length > 0));
  assert.ok(methods.some(m => m.editorNote));
  assert.ok(methods.some(m => !m.editorNote));
});

test('SDK data members are scoped to the public contract types', () => {
  assert.equal(types.Context.variants.Contract.label, 'Contract(ContractContext)');
  assert.equal(types.ContractContext.fields.fn_name.label, 'fn_name: Symbol');
  assert.equal(types.ContractExecutableRef.fields.owner.label, 'owner: Address');
  assert.equal(types.InvokeError.variants.Abort.label, 'Abort');
  assert.equal(types.TokenClient.fields, undefined);
});
