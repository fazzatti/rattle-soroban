// Regenerate the offline reference after an SDK change. This script never runs
// on package installation or in the language server. See tests/README.md.
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join, sep } from 'node:path';
import { parse } from 'parse5';
import { descriptions } from './sdk-notes.mjs';

const dir = process.argv[2];
if (!dir) throw new Error('Pass the soroban_sdk rustdoc directory.');
const parity = new URL('../../compiler/tests/parity/', import.meta.url);
const version = readFileSync(new URL('../host/Cargo.lock', parity), 'utf8')
  .match(/name = "soroban-sdk"\nversion = "([^"]+)"/)[1];
if (!readFileSync(join(dir, 'index.html'), 'utf8').includes(version)) {
  throw new Error(`Expected rustdoc for soroban-sdk ${version}.`);
}

const supported = new Set(['catalog.txt', 'generated.txt'].flatMap(file =>
  readFileSync(new URL(file, parity), 'utf8').trim().split('\n').map(row => row.split('\t')[0])));
const types = new Set([...supported].map(key => key.split('.')[0]));
// Contract types without inherent methods still need hover and type completion.
const authorization = readFileSync(new URL('../../compiler/src/soroban/stdlib/auth.rt', import.meta.url), 'utf8');
for (const [, name] of authorization.matchAll(/pub (?:struct|enum) (\w+)/g)) types.add(name);
types.add('InvokeError');
types.add('Executable');
types.add('CustomAccountInterface');
types.add('TokenInterface');
types.add('StellarAssetInterface');

const attr = (node, name) => node.attrs?.find(a => a.name === name)?.value;
const has = (node, name) => attr(node, 'class')?.split(' ').includes(name);
const child = (node, name) => node?.childNodes.find(n => has(n, name));
function* walk(node) {
  yield node;
  for (const n of node.childNodes ?? []) yield* walk(n);
}

function text(node) {
  if (node.nodeName === '#text') return node.value;
  if (has(node, 'doc-anchor') || has(node, 'tooltip') || has(node, 'where')) return '';
  return (node.childNodes ?? []).map(text).join('');
}

const compact = str => str.replace(/\s+/g, ' ').trim();
const escape = str => str.replace(/[\\`*_~[\]<>|]/g, '\\$&');
function inline(node) {
  if (has(node, 'doc-anchor')) return '';
  if (node.nodeName === '#text') return escape(node.value);
  if (node.tagName === 'code' || (node.tagName === 'a' && attr(node, 'title'))) {
    return '`' + compact(text(node)).replaceAll('`', 'ˋ') + '`';
  }
  return (node.childNodes ?? []).map(inline).join('');
}

// Keep the introduction and relevant call semantics. Leave full Rust examples,
// test utilities and arbitrary links in rustdoc, outside the editor popup.
function description(block) {
  const sections = [];
  let heading = '';
  let used = 0;
  for (const el of block?.childNodes ?? []) {
    if (/^h\d$/.test(el.tagName)) {
      heading = compact(text(el));
      continue;
    }
    if (heading && !/^(panics?|errors?|returns?|safety|notes?)$/i.test(heading)) continue;
    if (el.tagName !== 'p') continue;
    const line = compact(inline(el));
    if (!line || line.includes('://') || line.endsWith(':') || used + line.length > 1000) continue;
    if (!heading && sections.length >= 3) continue;
    if (heading && sections.at(-1)?.name !== heading) sections.push({ name: heading, lines: [] });
    if (!heading) sections.push({ name: '', lines: [] });
    sections.at(-1).lines.push(line);
    used += line.length;
  }
  return sections.map(({ name, lines }) => [
    ...(name ? [`**${name}**`] : []), ...lines
  ].join('\n\n')).join('\n\n');
}

// Only link to the pinned SDK repository, never a path from the machine
// where rustdoc ran. Generated methods may point at a macro invocation.
function sourceLink(node) {
  const source = child(node, 'src');
  if (!source) return undefined;
  const match = /^(?:\.\.\/)+src\/soroban_sdk\/([\w/]+\.rs)\.html#(\d+)(?:-(\d+))?$/.exec(attr(source, 'href'));
  if (!match) return undefined;
  return `${match[1]}#L${match[2]}` + (match[3] ? `-L${match[3]}` : '');
}

function method(section) {
  const header = child(section, 'code-header');
  const signature = compact(text(header)).replaceAll('ⓘ', '').replaceAll('( ', '(').replaceAll(', )', ')');
  const constraints = child(header, 'where');
  const bounds = constraints?.childNodes.map(text).join('').trimEnd();
  // A section without documentation has no enclosing method-toggle. Looking
  // for the next docblock would assign it the next method's documentation.
  const toggle = section.parentNode.parentNode;
  const docs = has(toggle, 'method-toggle') ? description(child(toggle, 'docblock')) : '';
  return { signature, bounds, docs, source: sourceLink(section) };
}

const entries = new Map();
for (const path of readdirSync(dir, { recursive: true }).sort()) {
  const parts = path.split(sep);
  if (parts.includes('xdr') || parts.includes('internal')) continue;
  const type = /^(?:struct|enum|trait)\.(\w+)\.html$/.exec(parts.at(-1))?.[1];
  if (!types.has(type)) continue;
  const page = readFileSync(join(dir, path), 'utf8');
  if (!page.includes('rust item-decl')) continue; // redirect to a public re-export
  if (entries.has(type)) throw new Error(`Ambiguous SDK type ${type}`);
  const entry = {
    path: ['soroban_sdk', ...parts.slice(0, -1), type].join('::'),
    page: parts.join('/'), declaration: '', docs: '', methods: {},
  };
  for (const node of walk(parse(page))) {
    const member = /^(structfield|variant)\.(\w+)$/.exec(attr(node, 'id'));
    if (member && !type.endsWith('Client')) {
      const [, kind, name] = member;
      const header = child(node, 'code-header') ?? node.childNodes.find(n => n.tagName === 'code');
      const label = compact(text(header));
      const siblings = node.parentNode.childNodes;
      const after = siblings[siblings.indexOf(node) + 1];
      const docs = after && has(after, 'docblock') ? description(after) : '';
      const group = kind === 'variant' ? 'variants' : 'fields';
      (entry[group] ??= {})[name] = { label, docs };
    } else if (has(node, 'sub-heading')) {
      entry.source = sourceLink(node);
    } else if (has(node, 'item-decl')) {
      entry.declaration = text(node).split(/\s*[{(]/)[0].replace(/;$/, '').trim();
    } else if (has(node, 'top-doc')) {
      entry.docs = description(child(node, 'docblock'));
    } else if (node.tagName === 'section') {
      const name = /^method\.(\w+)$/.exec(attr(node, 'id'))?.[1];
      if (name && supported.has(`${type}.${name}`)) entry.methods[name] = method(node);
    }
  }
  entries.set(type, entry);
}

// Bytes::to_buffer returns a type that has no public page in rustdoc.
// Keep this small entry in sync with soroban-sdk/src/bytes.rs.
entries.set('BytesBuffer', {
  path: 'soroban_sdk::bytes::BytesBuffer',
  declaration: 'pub struct BytesBuffer<const B: usize>',
  docs: 'A fixed-capacity buffer containing up to `B` bytes.',
  methods: { as_slice: { signature: 'pub fn as_slice(&self) -> &[u8]', docs: 'Borrow the occupied portion of the buffer.' } },
});

// These types are documented on their factory methods in rustdoc.
for (const key of ['Storage.instance', 'Storage.persistent', 'Storage.temporary', 'Deployer.with_stellar_asset']) {
  const [owner, name] = key.split('.');
  const method = entries.get(owner).methods[name];
  const target = entries.get(method.signature.split(' -> ').at(-1));
  target.docs ||= method.docs.split('\n\n')[0];
}

entries.get('Executable').docs ||= 'The executable associated with an address. It can be Wasm, a Stellar asset contract or an account.';
entries.get('CryptoHazmat').docs ||= 'Low-level cryptographic operations. Prefer the high-level methods on `Crypto` where available.';
for (const kind of ['Token', 'StellarAsset']) {
  const spec = entries.get(kind + 'FnSpec');
  spec.docs ||= `Generated specification entries for the \`${kind}Interface\` methods.`;
  // Rustdoc copies the interface method docs onto the specification
  // accessor. Keep the accessor's behavior separate from the invocation.
  for (const [name, method] of Object.entries(spec.methods)) {
    const entry = name.replace(/^spec_xdr_/, '');
    method.docs = `Return the encoded specification for \`${kind}Interface::${entry}\` without invoking the contract.`;
    method.editorNote = true;
  }
}

for (const name of types) {
  const entry = entries.get(name);
  if (!entry?.declaration || !entry.docs) throw new Error(`Missing type help for ${name}`);
  entry.methods = Object.fromEntries(Object.entries(entry.methods).sort());
}
for (const key of supported) {
  const [type, name] = key.split('.');
  const value = entries.get(type).methods[name];
  if (!value?.signature.includes(`fn ${name}`) || !value.signature.includes('(')) {
    throw new Error(`Missing signature for ${key}`);
  }
  const note = descriptions[key] ?? descriptions[name];
  if (!value.docs && note) {
    value.docs = note;
    value.editorNote = true;
  }
  if (!value.docs) throw new Error(`Missing documentation for ${key}`);
}

const catalog = { version, types: Object.fromEntries([...entries].sort()) };
writeFileSync(new URL('../server/src/sdk.json', import.meta.url), JSON.stringify(catalog, null, 2) + '\n');
