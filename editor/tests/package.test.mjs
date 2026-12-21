import { test } from 'node:test';
import { createHash } from 'node:crypto';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { fileURLToPath } from 'node:url';

const file = path => readFile(new URL('../' + path, import.meta.url));
const manifest = JSON.parse(await file('package.json'));

test('only .rt is associated with Rattle', () => {
  assert.deepEqual(manifest.contributes.languages.flatMap(lang => lang.extensions), ['.rt']);
  assert.equal(manifest.contributes.grammars[0].scopeName, 'source.rattle');
});

test('manual verification has a trust gate and a machine-local compiler setting', () => {
  const proof = manifest.contributes.commands.find(command => command.command === 'rattle.verify');
  assert.match(proof.enablement, /isWorkspaceTrusted/);
  assert.match(proof.enablement, /resourceScheme == file/);
  assert.equal(manifest.contributes.configuration.properties['rattle.compilerPath'].scope, 'machine');
  assert.equal(manifest.capabilities.untrustedWorkspaces.supported, 'limited');
});

test('the extension ships the project license and attribution for both runtimes', async () => {
  assert.deepEqual(await file('LICENSE'), await file('../LICENSE'));
  const notices = (await file('dist/THIRD_PARTY_NOTICES.txt')).toString();
  assert.match(notices, /vscode-languageclient \d/);
  assert.match(notices, /lsp-server \d/);
  assert.match(notices, /rustc_lexer \d/);
  assert.match(notices, /soroban-sdk \d/);
});

test('published files do not contain the builder’s private paths', async () => {
  const files = await Promise.all(manifest.files.map(file));
  for (const data of files) {
    assert.equal(data.includes(fileURLToPath(new URL('../', import.meta.url))), false);
    assert.equal(data.includes(homedir() + '/'), false);
  }
});

test('the VSIX has one platform-neutral server and no runtime npm installation', () => {
  assert.equal(manifest.dependencies, undefined);
  assert.equal(manifest.files.filter(f => f.endsWith('.wasm')).length, 1);
  assert.ok(manifest.files.includes('dist/server.wasm'));
  assert.ok(manifest.files.includes('dist/worker.js'));
  assert.ok(manifest.files.includes(manifest.main.slice(2)));
  assert.ok(!manifest.files.some(f => f.includes('*') || f.includes('node_modules')));
});

test('the bundled client does not ship the external server launcher or process-tree utilities', async () => {
  const client = (await file('dist/extension.js')).toString();
  assert.doesNotMatch(client, /vscode-languageclient\/lib\/node\/|taskkill|terminateTree|\/bin\/sh/);
  assert.deepEqual(client.match(/require\("(?:node:)?child_process"\)/g), ['require("node:child_process")']);
});

test('the verification theme is confined to the output channel', () => {
  const output = manifest.contributes.languages.find(lang => lang.id === 'rattle-verification');
  assert.deepEqual(output.extensions, []);
  assert.deepEqual(output.aliases, []);
  const grammar = manifest.contributes.grammars.find(g => g.language === output.id);
  assert.equal(grammar.scopeName, 'text.rattle-verification');
  assert.ok(manifest.files.includes(grammar.path.slice(2)));
});

test('Rattle files declare light and dark icons without switching the user’s file theme', () => {
  const language = manifest.contributes.languages.find(lang => lang.id === 'rattle');
  assert.deepEqual(language.icon, {
    light: './assets/rattle-light.svg',
    dark: './assets/rattle-dark.svg',
  });
  assert.equal(manifest.contributes.iconThemes, undefined);
  assert.equal(manifest.contributes.configurationDefaults?.['workbench.iconTheme'], undefined);
  assert.equal(manifest.contributes.languages.find(lang => lang.id === 'rattle-verification').icon, undefined);
});

test('the light file icon is a self-contained 16-pixel R included in the package', async () => {
  const name = 'assets/rattle-light.svg';
  assert.ok(manifest.files.includes(name));
  const svg = (await file(name)).toString();
  assert.match(svg, /viewBox="0 0 16 16"/);
  assert.doesNotMatch(svg, /<(?:image|script|foreignObject|text)\b|href=|url\((?!#(?:stem|check)\))/i);
  assert.equal(svg.match(/<path /g)?.length, 2);
});

test('the light file icon shades both the R and its check mark', async () => {
  const svg = (await file('assets/rattle-light.svg')).toString();
  assert.match(svg, /<linearGradient id="stem"/);
  assert.match(svg, /<path fill="url\(#stem\)"/);
  assert.match(svg, /<linearGradient id="check"/);
  assert.match(svg, /<path fill="url\(#check\)"/);
});

test('the dark file icon keeps the same letter in a different palette', async () => {
  const name = 'assets/rattle-dark.svg';
  assert.ok(manifest.files.includes(name));
  const dark = (await file(name)).toString();
  const light = (await file('assets/rattle-light.svg')).toString();
  assert.notEqual(dark, light);
  const shapes = svg => [...svg.matchAll(/<path [^>]*d="([^"]+)"/g)].map(match => match[1]);
  assert.deepEqual(shapes(dark), shapes(light));
});

test('the extension badge preserves both paths of the Stellar monogram', async () => {
  const svg = (await file('assets/icon.svg')).toString();
  const badge = svg.split('<g id="stellar"')[1];
  assert.ok(badge, 'keep the Stellar badge separate from the R');
  const paths = [...badge.matchAll(/<path [^>]*d="([^"]+)"/g)].map(match => match[1]);
  // First two paths of the official 2026 black RGB logo, one d value per line.
  assert.equal(createHash('sha256').update(paths.join('\n') + '\n').digest('hex'),
    '27846c7137c3795c5bb3cab9d886a70dfd28af94ffba2b80cc7e243a119d6c4e');
});

test('the Marketplace icon is a 512-pixel square PNG', async () => {
  assert.ok(manifest.files.includes(manifest.icon));
  assert.match(manifest.icon, /\.png$/);
  const png = await file(manifest.icon);
  assert.equal(png.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
  assert.equal(png.readUInt32BE(16), 512);
  assert.equal(png.readUInt32BE(20), 512);
});
