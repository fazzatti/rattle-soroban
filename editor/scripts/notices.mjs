// Include the licenses of the crates selected for Wasm and the JS actually
// present in the bundle, without packaging node_modules or a Cargo registry.
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const text = path => readFileSync(path, 'utf8').trim();

export function notices(metadata, bundle) {
  const sections = new Map();
  function add(pkg, dir) {
    const files = readdirSync(dir).filter(name => /^(licen[sc]e|copyright|notice)\b/i.test(name));
    const terms = files.map(name => text(join(dir, name)));
    // Some upstream crates specify Apache-2.0 in Cargo but omit its file.
    if (!terms.length && pkg.license.includes('Apache-2.0')) {
      terms.push(text('../compiler/src/soroban/stdlib/LICENSE'));
    }
    if (!terms.length) throw new Error(`Missing terms for ${pkg.name}`);
    const key = terms.join('\n\n');
    if (!sections.has(key)) sections.set(key, []);
    sections.get(key).push(`${pkg.name} ${pkg.version} (${pkg.license})`);
  }

  for (const pkg of metadata.packages.filter(p => p.source)) add(pkg, dirname(pkg.manifest_path));
  const dirs = new Set();
  for (const path of Object.keys(bundle.inputs)) {
    const match = /^(.*node_modules\/(?:@[^/]+\/)?[^/]+)\//.exec(path);
    if (match) dirs.add(match[1]);
  }
  for (const dir of dirs) add(JSON.parse(text(join(dir, 'package.json'))), dir);

  const sdk = text('../compiler/tests/parity/Cargo.lock').match(/name = "soroban-sdk"\nversion = "([^"]+)"/)[1];
  const header = [
    'Third-party notices for Rattle for Soroban',
    '',
    `SDK signatures and API documentation adapted from soroban-sdk ${sdk} for editor display.`,
    'Stellar Development Foundation, Apache-2.0',
    'https://github.com/stellar/rs-soroban-sdk',
    `Includes unmodified source files from soroban-sdk ${sdk} and soroban-sdk-macros ${sdk}.`,
    'Includes unmodified source files from soroban-env-common (version listed below).',
    'Host function signatures and descriptions adapted from soroban-env-common.',
    'Stellar Development Foundation, Apache-2.0',
    'https://github.com/stellar/rs-soroban-env',
    'The bundled language server contains Rust standard library code.',
    'The Rust Project Developers, Apache-2.0',
    'https://github.com/rust-lang/rust',
    '',
    text('../compiler/src/soroban/stdlib/LICENSE'),
  ];
  for (const [license, packages] of sections) {
    header.push('', '-----', '', ...packages.sort(), '', license);
  }
  writeFileSync('dist/THIRD_PARTY_NOTICES.txt', header.join('\n') + '\n');
}
