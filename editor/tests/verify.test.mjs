import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, rm, symlink, writeFile, access } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';
import { currentTarget, findCompiler, proofIsCurrent, verify, unavailable } from '../src/verify.js';

const saved = { languageId: 'rattle', isDirty: false, uri: { scheme: 'file', fsPath: '/contracts/app.rt' } };

test('restricted mode never invokes a verifier', () => {
  assert.match(unavailable(saved, false), /trust/i);
});

test('unsaved changes are not silently verified against the old file', () => {
  assert.match(unavailable({ ...saved, isDirty: true }, true), /save/i);
});

test('a virtual document cannot run a local command', () => {
  assert.match(unavailable({ ...saved, uri: { scheme: 'git' } }, true), /local/i);
});

test('the proof command ignores unrelated languages', () => {
  assert.match(unavailable({ ...saved, languageId: 'rust' }, true), /Rattle/);
});

test('a saved and trusted contract can be verified', () => {
  assert.equal(unavailable(saved, true), undefined);
});

test('a relative machine override never resolves against the open folder', async () => {
  await assert.rejects(findCompiler('./rattle-soroban'), /absolute/i);
});

test('an explicit executable takes precedence over discovery', async () => {
  assert.equal(await findCompiler(process.execPath, ''), process.execPath);
});

test('a missing override does not fall back to a different version', async () => {
  await assert.rejects(findCompiler(join(tmpdir(), 'missing-rattle-soroban-binary')), /executable/i);
});

test('lookup skips relative PATH entries and supports installation next to the Stellar plugin', async t => {
  const home = await mkdtemp(join(tmpdir(), 'rattle install '));
  t.after(() => rm(home, { recursive: true, force: true }));
  const name = process.platform === 'win32' ? 'rattle-soroban.exe' : 'rattle-soroban';
  await symlink(process.execPath, join(home, name));
  const found = await findCompiler('', ['.', 'relative', home].join(delimiter));
  assert.equal(found, join(home, name));
});

test('the verification subprocess treats spaces and shell metacharacters as literal file names', { skip: process.platform === 'win32' }, async t => {
  const dir = await mkdtemp(join(tmpdir(), 'rattle arguments '));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const input = join(dir, 'test; $(echo unexpected).rt');
  let text = '';
  await access('/bin/echo');
  const code = await verify('/bin/echo', input, chunk => { text += chunk; }, new AbortController().signal);
  assert.equal(code, 0);
  assert.equal(text.trim(), 'verify ' + input);
});

test('explain shows expanded rules and scope in one full verification', { skip: process.platform === 'win32' }, async () => {
  let text = '';
  const code = await verify('/bin/echo', '/project dir/token.rt', chunk => { text += chunk; }, new AbortController().signal, undefined, true);
  assert.equal(code, 0);
  assert.equal(text.trim(), 'verify /project dir/token.rt --expand --explain');
});

test('closing or changing the document immediately invalidates a displayed proof', () => {
  const doc = { ...saved, version: 4 };
  assert.equal(proofIsCurrent(doc, 4), true);
  for (const update of [{ version: 5 }, { isClosed: true }, { isDirty: true }]) {
    assert.equal(proofIsCurrent({ ...doc, ...update }, 4), false);
  }
});

test('a receipt is a local compiler argument and cannot supply commands', { skip: process.platform === 'win32' }, async () => {
  let text = '';
  const run = (baseline, method) => verify('/bin/echo', '/app.rt', chunk => { text += chunk; },
    new AbortController().signal, method, true, baseline);
  assert.equal(await run({ path: '/old build/receipt.json', profile: 'sep41@0.5.2' }), 0);
  assert.equal(text.trim(), 'verify /app.rt --expand --explain --compare /old build/receipt.json --profile sep41@0.5.2');
  text = '';
  assert.equal(await run({ path: '/baseline.json', goal: 'memory' }), 0);
  assert.equal(text.trim(), 'verify /app.rt --expand --explain --compare /baseline.json --optimize-for memory');
  await assert.rejects(run({ path: '/baseline.json', goal: '--other' }), /Unknown/);
  await assert.rejects(run({ path: 'receipt.json' }), /whole-contract/);
  await assert.rejects(run({ path: '/receipt.json' }, 'balance'), /whole-contract/);
  await assert.rejects(run({ path: '/receipt.json', profile: '--other' }), /Unknown/);
});

test('a method command is bound to one file and version', () => {
  const doc = { uri: 'file:///a.rt', version: 8 };
  assert.equal(currentTarget(doc, { uri: 'file:///a.rt', version: 8, name: 'increment' }), true);
  assert.equal(currentTarget(doc, { uri: 'file:///b.rt', version: 8, name: 'increment' }), false);
  assert.equal(currentTarget(doc, { uri: 'file:///a.rt', version: 7, name: 'increment' }), false);
});

test('a missing or malformed method never falls back to a full verification', () => {
  const doc = { uri: 'file:///a.rt', version: 8 };
  assert.equal(currentTarget(doc, null), false);
  assert.equal(currentTarget(doc, { ...doc, name: '--verbose' }), false);
  assert.equal(currentTarget(doc, { ...doc, name: 'main --verbose' }), false);
});

test('the selected method is a separate compiler argument', { skip: process.platform === 'win32' }, async () => {
  let text = '';
  const code = await verify('/bin/echo', '/project dir/counter.rt', chunk => { text += chunk; }, new AbortController().signal, 'increment');
  assert.equal(code, 0);
  assert.equal(text.trim(), 'verify /project dir/counter.rt --function increment');
});

test('cancellation stops only the requested proof', { skip: process.platform === 'win32' }, async t => {
  const dir = await mkdtemp(join(tmpdir(), 'rattle cancel '));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const file = join(dir, 'check');
  await writeFile(file, '#!/bin/sh\nexec sleep 30\n', { mode: 0o700 });
  const cancel = new AbortController();
  const check = verify(file, '/test.rt', () => {}, cancel.signal);
  cancel.abort();
  await assert.rejects(check, { name: 'AbortError' });
});
