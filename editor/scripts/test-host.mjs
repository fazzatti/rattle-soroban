// Exercise the packaged VSIX. The development extension is only a test driver.
import { execFileSync } from 'node:child_process';
import { copyFile, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { downloadAndUnzipVSCode, resolveCliPathFromVSCodeExecutablePath, runTests } from '@vscode/test-electron';

process.chdir(fileURLToPath(new URL('..', import.meta.url)));
const executable = process.env.VSCODE_EXECUTABLE_PATH ||
  await downloadAndUnzipVSCode(process.env.VSCODE_TEST_VERSION || 'stable');
const profile = await mkdtemp(join(tmpdir(), 'rattle-vsix-'));
const data = join(profile, 'data');
const extensions = join(profile, 'extensions');
const folder = join(profile, 'Test contracts');
const args = [`--user-data-dir=${data}`, `--extensions-dir=${extensions}`];
try {
  await mkdir(join(data, 'User'), { recursive: true });
  await mkdir(folder);
  await writeFile(join(data, 'User', 'settings.json'), JSON.stringify({
    'telemetry.telemetryLevel': 'off', 'extensions.autoUpdate': false, 'extensions.autoCheckUpdates': false,
    'update.mode': 'none', 'workbench.startupEditor': 'none', 'chat.disableAIFeatures': true,
    'editor.minimap.enabled': false, 'editor.stickyScroll.enabled': false, 'editor.fontSize': 14,
    'git.enabled': false, 'security.workspace.trust.enabled': false,
    'rattle.compilerPath': process.env.RATTLE_TEST_COMPILER || '',
  }));
  await copyFile('../examples/verified-counter/counter.rt', join(folder, 'counter.rt'));
  await copyFile('../examples/vault/vault.rt', join(folder, 'vault.rt'));
  await copyFile('../examples/verification-failures/wrong-increment.rt', join(folder, 'wrong.rt'));
  execFileSync(resolveCliPathFromVSCodeExecutablePath(executable),
    [...args, '--install-extension', resolve('../target/rattle-soroban.vsix'), '--force'],
    { stdio: 'inherit', timeout: 60000 });
  await runTests({
    vscodeExecutablePath: executable,
    extensionDevelopmentPath: resolve('tests/host'),
    extensionTestsPath: resolve('tests/host/run.cjs'),
    launchArgs: [folder, ...args, '--disable-telemetry', '--disable-gpu', '--skip-welcome'],
    extensionTestsEnv: {
      RATTLE_EXTENSIONS_DIR: extensions,
      RATTLE_TEST_COMPILER: process.env.RATTLE_TEST_COMPILER || '',
    },
  });
} finally {
  await rm(profile, { recursive: true, force: true, maxRetries: 3 });
}
