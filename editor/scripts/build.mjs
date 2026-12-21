import { build } from 'esbuild';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { notices } from './notices.mjs';
import { bundleSources } from './sources.mjs';

process.chdir(fileURLToPath(new URL('..', import.meta.url)));
const target = 'wasm32-unknown-unknown';
const manifest = ['--manifest-path', 'server/Cargo.toml', '--locked'];
const metadata = JSON.parse(execFileSync('cargo', [
  'metadata', ...manifest, '--format-version=1', '--filter-platform', target,
], { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }));

const flags = [
  '-C', 'link-arg=-z', '-C', 'link-arg=stack-size=16777216',
  '-C', 'link-arg=--max-memory=268435456',
];
// Panic locations must not disclose the name of a builder or its checkout.
const paths = new Map([[homedir(), '/home'], [resolve('..'), '/rattle']]);
for (const pkg of metadata.packages.filter(p => p.source)) {
  paths.set(dirname(dirname(pkg.manifest_path)), '/registry');
}
paths.set(execFileSync('rustc', ['--print', 'sysroot'], { encoding: 'utf8' }).trim(), '/rust');
for (const [from, to] of paths) flags.push(`--remap-path-prefix=${from}=${to}`);

execFileSync('cargo', ['build', ...manifest, '--release', '--target', target, '--lib'], {
  stdio: 'inherit', env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join('\x1f') },
});
mkdirSync('dist', { recursive: true });
mkdirSync('../target', { recursive: true });
const modulePath = join(metadata.target_directory, target, 'release/rattle_soroban_lsp.wasm');
const module = new WebAssembly.Module(readFileSync(modulePath));
if (WebAssembly.Module.imports(module).length) throw new Error('The server must be self-contained.');
copyFileSync(modulePath, 'dist/server.wasm');
copyFileSync('src/worker.js', 'dist/worker.js');

const result = await build({
  bundle: true, entryPoints: ['src/extension.js'], external: ['vscode'], platform: 'node',
  target: 'node22', format: 'cjs', minify: true, outfile: 'dist/extension.js', metafile: true,
});
await bundleSources();
notices(metadata, result.metafile);
