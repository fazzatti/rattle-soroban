// Package unmodified Rust source for Go to Definition. The lockfile used by
// the parity contracts controls both the version and the archive checksum.
// Only the extension build can download a crate. The editor reads local data.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';

const lock = readFileSync(new URL('../../compiler/tests/parity/Cargo.lock', import.meta.url), 'utf8');
const reference = JSON.parse(readFileSync(new URL('../server/src/sdk.json', import.meta.url), 'utf8'));

function pinned(name) {
  const packages = lock.split('[[package]]').filter(p => p.startsWith(`\nname = "${name}"\n`));
  if (packages.length !== 1) throw new Error(`Expected one locked version of ${name}`);
  const [, version] = packages[0].match(/\nversion = "([\d.]+)"/);
  const [, checksum] = packages[0].match(/\nchecksum = "([a-f0-9]{64})"/);
  return { name, version, checksum, prefix: `${name}-${version}` };
}

async function archive(pkg) {
  const file = pkg.prefix + '.crate';
  const cache = join(process.env.CARGO_HOME || join(homedir(), '.cargo'), 'registry', 'cache');
  for (const registry of existsSync(cache) ? readdirSync(cache) : []) {
    const path = join(cache, registry, file);
    if (existsSync(path)) return readFileSync(path);
  }
  if (process.env.CARGO_NET_OFFLINE === 'true') throw new Error(`Missing cached source archive ${file} in offline mode.`);
  const url = `https://static.crates.io/crates/${pkg.name}/${file}`;
  const response = await fetch(url, { signal: AbortSignal.timeout(30000) });
  if (!response.ok) throw new Error(`Cannot read ${file} (HTTP ${response.status})`);
  return Buffer.from(await response.arrayBuffer());
}

async function unpack(pkg, dir) {
  const input = await archive(pkg);
  if (createHash('sha256').update(input).digest('hex') !== pkg.checksum) {
    throw new Error(`Source archive for ${pkg.prefix} does not match Cargo.lock`);
  }
  execFileSync('tar', ['-xzf', '-', '-C', dir, pkg.prefix + '/src'], { input });
}

const sdk = pinned('soroban-sdk');
const macros = pinned('soroban-sdk-macros');
const common = pinned('soroban-env-common');

function indexSources(dir) {
  const sources = new Map();
  const locations = new Map();
  function file(pkg, name) {
    const path = `/${pkg.prefix}/src/${name}`;
    if (!sources.has(path)) sources.set(path, readFileSync(join(dir, path), 'utf8').split('\n'));
    return path;
  }
  function locate(key, path, name, pattern, first = 1, last = Infinity) {
    const lines = sources.get(path);
    for (let i = first - 1; i < Math.min(last, lines.length); i++) {
      const found = pattern.exec(lines[i]);
      if (!found) continue;
      const character = found.index + found[0].lastIndexOf(name);
      const start = { line: i, character };
      const end = { line: i, character: character + name.length };
      if (character < 0 || lines[i].slice(character, end.character) !== name) break;
      locations.set(key, { uri: 'rattle-sdk:' + path, range: { start, end } });
      return;
    }
    throw new Error(`No declaration for ${key} in ${path} (lines ${first} to ${last})`);
  }

  function fromRustdoc(owner, key, name, span) {
    const [, source, start, end] = span.match(/^([\w/]+\.rs)#L(\d+)(?:-L(\d+))?$/);
    const path = file(sdk, source);
    const first = Number(start);
    const last = Number(end || start);
    const line = sources.get(path)[first - 1];
    // Generated token clients, argument builders and specification getters
    // all come from the corresponding trait method.
    if (source === 'token.rs' && /(?:Client|Args|FnSpec)$/.test(owner)) {
      if (name === 'new' || key === owner) {
        return locate(key, path, owner, new RegExp(`"${owner}"`), first, last);
      }
      const method = name.replace(/^(?:try_|spec_xdr_)/, '');
      const trait = owner.startsWith('StellarAsset') ? 'StellarAssetInterface' : 'TokenInterface';
      return fromRustdoc(trait, key, method, reference.types[trait].source);
    }
    // Rustdoc records the macro invocation. Open the implementation of this
    // method in the macro body rather than the line invoking the macro.
    if (/^impl_(bytesn_repr|num_wrapping_val_type)!/.test(line)) {
      const definition = file(sdk, line.startsWith('impl_bytesn') ? 'bytes.rs' : 'num.rs');
      const macro = line.split('!')[0];
      const lines = sources.get(definition);
      const begin = lines.findIndex(l => l.startsWith(`macro_rules! ${macro} `));
      const stop = lines.indexOf('}', begin);
      return locate(key, definition, name, new RegExp(`\\bfn\\s+${name}\\b`), begin + 1, stop);
    }
    const pattern = key === owner
      ? new RegExp(`\\b(?:struct|trait|enum)\\s+${name}\\b`)
      : new RegExp(`\\bfn\\s+${name}\\b`);
    locate(key, path, name, pattern, first, last);
  }

  for (const [owner, data] of Object.entries(reference.types)) {
    if (owner === 'Val' || owner === 'BytesBuffer') {
      const path = owner === 'Val' ? file(common, 'val.rs') : file(sdk, 'bytes.rs');
      locate(owner, path, owner, new RegExp(`^pub struct ${owner}\\b`));
      for (const name of Object.keys(data.methods)) {
        if (owner === 'Val' && (name === 'from_i32' || name === 'from_u32')) {
          const numeric = file(common, 'num.rs');
          const lines = sources.get(numeric);
          const begin = lines.indexOf('impl Val {');
          locate(owner + '.' + name, numeric, name, new RegExp(`\\bfn ${name}\\b`),
            begin + 1, lines.indexOf('}', begin));
          continue;
        }
        locate(owner + '.' + name, path, name, new RegExp(`\\bfn ${name}\\b`), locations.get(owner).range.start.line + 1);
      }
      continue;
    }
    fromRustdoc(owner, owner, owner, data.source);
    for (const [name, method] of Object.entries(data.methods)) {
      // contracttype supplies spec_xdr for the type, with no handwritten fn.
      if (name === 'spec_xdr') {
        locations.set(owner + '.' + name, locations.get(owner));
        continue;
      }
      fromRustdoc(owner, owner + '.' + name, name, method.source);
    }
    for (const name of Object.keys(data.fields || data.variants || {})) {
      const [, source, first, last] = data.source.match(/^(.+)#L(\d+)-L(\d+)$/);
      locate(owner + '.' + name, file(sdk, source), name, new RegExp(`^\\s*(?:pub )?${name}\\b`), Number(first), Number(last));
    }
  }
  for (const name of ['contract', 'contractimpl', 'contracttype', 'contractevent', 'contracterror', 'contractclient', 'contractmeta', 'symbol_short']) {
    locate(name, file(macros, 'lib.rs'), name, new RegExp(`^pub fn ${name}\\b`));
  }
  for (const [name, source] of Object.entries({
    vec: 'vec', map: 'map', bytes: 'bytes', bytesn: 'bytes', log: 'logs',
    assert_with_error: 'lib', panic_with_error: 'lib',
  })) {
    locate(name, file(sdk, source + '.rs'), name, new RegExp(`^macro_rules! ${name}\\b`));
  }
  locate('Error', file(common, 'error.rs'), 'Error', /^pub struct Error\b/);
  locate('TryFromVal', file(common, 'convert.rs'), 'TryFromVal', /^pub trait TryFromVal\b/);
  for (const [trait, source, method] of [
    ['IntoVal', 'env.rs', 'into_val'], ['ToXdr', 'xdr.rs', 'to_xdr'],
    ['UnwrapOptimized', 'unwrap.rs', 'unwrap_optimized'],
  ]) {
    const path = file(sdk, source);
    locate(trait, path, trait, new RegExp(`^pub trait ${trait}\\b`));
    locate(trait + '.' + method, path, method, new RegExp(`\\bfn ${method}\\b`));
  }
  return {
    locations: Object.fromEntries(locations),
    sources: Object.fromEntries([...sources].map(([name, lines]) => [name, lines.join('\n')])),
  };
}

export async function bundleSources() {
  if (reference.version !== sdk.version) throw new Error('Regenerate the SDK catalog before packaging.');
  const dir = mkdtempSync(join(tmpdir(), 'rattle-sdk-'));
  try {
    for (const pkg of [sdk, macros, common]) await unpack(pkg, dir);
    const { locations, sources } = indexSources(dir);
    writeFileSync('dist/sdk-locations.json', JSON.stringify(locations));
    writeFileSync('dist/sdk-sources.json', JSON.stringify(sources));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
