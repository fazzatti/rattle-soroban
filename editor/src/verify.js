const { spawn } = require('node:child_process');
const { access, stat } = require('node:fs/promises');
const { constants } = require('node:fs');
const { homedir } = require('node:os');
const { join, delimiter, isAbsolute } = require('node:path');

function unavailable(document, trusted) {
  if (!trusted) return 'Verification requires a trusted workspace.';
  if (document?.languageId !== 'rattle') return 'Open a Rattle contract first.';
  if (document.uri.scheme !== 'file' || !document.uri.fsPath.endsWith('.rt')) {
    return 'Verification requires a local .rt file.';
  }
  if (document.isDirty) return 'Save your changes before verifying this contract.';
}

async function executable(path) {
  try {
    await access(path, constants.X_OK);
    return (await stat(path)).isFile();
  } catch {
    return false;
  }
}

async function findCompiler(override, search = process.env.PATH || '') {
  if (override) {
    if (!isAbsolute(override)) throw new Error('Use an absolute path for rattle.compilerPath.');
    if (!await executable(override)) throw new Error('rattle.compilerPath must point to an executable file.');
    return override;
  }
  // Both installation options ship the same executable. Never resolve a
  // workspace-relative command, run a shell or ask the CLI to pick a file.
  const name = process.platform === 'win32' ? 'rattle-soroban.exe' : 'rattle-soroban';
  const directories = [...search.split(delimiter), join(homedir(), '.local', 'bin')];
  for (const directory of new Set(directories.filter(isAbsolute))) {
    const path = join(directory, name);
    if (await executable(path)) return path;
  }
}

function currentTarget(document, target) {
  return !!target && typeof target.name === 'string' && /^[a-zA-Z_][a-zA-Z0-9_]*$/.test(target.name)
    && target.uri === document.uri.toString() && target.version === document.version;
}

function proofIsCurrent(document, version) {
  return !document.isClosed && !document.isDirty && document.version === version;
}

function verify(binary, source, output, signal, method, explain = false, baseline) {
  return new Promise((resolve, reject) => {
    const args = ['verify', source];
    if (method !== undefined) args.push('--function', method);
    if (explain) args.push('--expand', '--explain');
    if (baseline) {
      if (method !== undefined || !isAbsolute(baseline.path)) throw new Error('Select a local receipt for a whole-contract comparison.');
      args.push('--compare', baseline.path);
      if (baseline.goal !== undefined) {
        if (!['cpu', 'memory'].includes(baseline.goal)) throw new Error('Unknown optimization goal in this receipt.');
        args.push('--optimize-for', baseline.goal);
      }
      if (baseline.profile) {
        if (baseline.profile !== 'sep41@0.5.2') throw new Error('Unknown verification profile in this receipt.');
        args.push('--profile', baseline.profile);
      }
    }
    const child = spawn(binary, args, {
      signal, shell: false, cwd: homedir(), windowsHide: true,
      env: { ...process.env, NO_COLOR: '1' }, stdio: ['ignore', 'pipe', 'pipe'],
    });
    child.stdout.setEncoding('utf8').on('data', output);
    child.stderr.setEncoding('utf8').on('data', output);
    child.once('error', reject);
    child.once('close', resolve);
  });
}

module.exports = { unavailable, findCompiler, currentTarget, proofIsCurrent, verify };
