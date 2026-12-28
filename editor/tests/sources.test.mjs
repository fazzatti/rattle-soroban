import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const file = path => readFile(new URL('../' + path, import.meta.url), 'utf8');
const manifest = JSON.parse(await file('package.json'));
const sdk = JSON.parse(await file('server/src/sdk.json'));
const sources = JSON.parse(await file('dist/sdk-sources.json'));
const locations = JSON.parse(await file('dist/sdk-locations.json'));

test('the VSIX includes the Rust sources and their locations', () => {
  assert.ok(manifest.files.includes('dist/sdk-sources.json'));
  assert.ok(manifest.files.includes('dist/sdk-locations.json'));
  assert.ok(Object.keys(sources).every(path => /^\/soroban-(?:sdk(?:-macros)?|env-common)-[\d.]+\/src\/[\w/]+\.rs$/.test(path)));
});

test('every catalog type, method, field and variant has a packaged definition', () => {
  for (const [type, entry] of Object.entries(sdk.types)) {
    assert.ok(locations[type], type);
    for (const member of Object.keys({ ...entry.methods, ...entry.fields, ...entry.variants })) {
      const key = type + '.' + member;
      assert.ok(locations[key], key);
    }
  }
});

test('every location selects its declaration in an actual bundled source file', () => {
  for (const [key, { uri, range: { start, end } }] of Object.entries(locations)) {
    const [owner, member] = key.split('.');
    const token = /^(Token|StellarAsset)(Client|Args|FnSpec)$/.test(owner);
    const expected = member === 'spec_xdr' || (token && member === 'new') ? owner
      : token && member ? member.replace(/^(?:try_|spec_xdr_)/, '') : member ?? owner;
    assert.equal(start.line, end.line);
    assert.match(uri, /^rattle-sdk:\//);
    const text = sources[uri.slice('rattle-sdk:'.length)];
    const line = text.split('\n')[start.line];
    assert.equal(line.slice(start.character, end.character), expected, key);
  }
});

test('the two balance methods refer to distinct interface declarations', () => {
  const token = locations['TokenClient.balance'];
  const asset = locations['StellarAssetClient.try_balance'];
  assert.deepEqual(locations['TokenFnSpec.spec_xdr_balance'], token);
  assert.deepEqual(locations['StellarAssetFnSpec.spec_xdr_balance'], asset);
  assert.equal(token.uri, asset.uri);
  assert.notEqual(token.range.start.line, asset.range.start.line);
  const lines = sources[token.uri.slice('rattle-sdk:'.length)].split('\n');
  assert.match(lines[token.range.start.line], /fn balance\(env: Env, id: Address\) -> i128/);
  assert.match(lines[asset.range.start.line], /fn balance\(env: Env, id: Address\) -> i128/);
});

test('the SDK archive follows the version of the parity contracts', () => {
  assert.ok(locations.Env.uri.endsWith(`/soroban-sdk-${sdk.version}/src/env.rs`));
  assert.ok(locations.contractevent.uri.endsWith(`/soroban-sdk-macros-${sdk.version}/src/lib.rs`));
  assert.match(locations.Val.uri, /soroban-env-common-.*\/src\/val\.rs$/);
  for (const name of ['from_i32', 'from_u32']) {
    const { uri, range } = locations['Val.' + name];
    assert.match(uri, /soroban-env-common-.*\/src\/num\.rs$/);
    const lines = sources[uri.slice('rattle-sdk:'.length)].split('\n');
    const first = lines.indexOf('impl Val {');
    assert.ok(first >= 0 && range.start.line > first && range.start.line < lines.indexOf('}', first));
  }
  assert.deepEqual(locations['Context.spec_xdr'], locations.Context);
});
