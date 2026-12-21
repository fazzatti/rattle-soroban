// Build from an explicit payload. Keep npm configuration and build hooks out
// of the installed extension without modifying the developer's package.json.
import { createVSIX } from '@vscode/vsce';
import { mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

process.chdir(fileURLToPath(new URL('..', import.meta.url)));
const { scripts, devDependencies, overrides, files, ...manifest } =
  JSON.parse(readFileSync('package.json', 'utf8'));
const output = resolve('../target/rattle-soroban.vsix');
const stage = mkdtempSync(join(dirname(output), 'vsix-'));
try {
  const include = [];
  for (const file of files) {
    if (!/^[\w.-]+(?:\/[\w.-]+)*$/.test(file) || file.split('/').includes('..')) {
      throw new Error(`Expected a relative file in the extension payload: ${file}`);
    }
    const name = file === 'LICENSE' ? 'LICENSE.txt' : file;
    const path = join(stage, name);
    mkdirSync(dirname(path), { recursive: true });
    // All entries are data for VS Code, including the Wasm loaded by the worker.
    writeFileSync(path, readFileSync(file), { flag: 'wx' });
    include.push('!' + name);
  }
  manifest.license = 'SEE LICENSE IN LICENSE.txt';
  writeFileSync(join(stage, 'package.json'), JSON.stringify(manifest, null, 2) + '\n');
  writeFileSync(join(stage, '.vscodeignore'), ['**', ...include].join('\n'));
  const packagePath = join(stage, 'rattle-soroban.vsix');
  await createVSIX({ cwd: stage, packagePath, dependencies: false });
  renameSync(packagePath, output);
  console.log(`VSIX ready at ${output}`);
} finally {
  rmSync(stage, { recursive: true, force: true });
}
