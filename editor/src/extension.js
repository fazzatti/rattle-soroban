const vscode = require('vscode');
const { Worker, MessageChannel } = require('node:worker_threads');
const { join } = require('node:path');
const { readFile } = require('node:fs/promises');
const { PortMessageReader, PortMessageWriter } = require('vscode-jsonrpc/node');
// The common client accepts our message ports directly. The Node client
// also bundles launchers and process-tree termination for external servers.
const { LanguageClient, State } = require('vscode-languageclient');
const { registerVerification } = require('./proof-actions');
const { registerConditions } = require('./conditions');

let client;
let activeWorker;
let cancelProof;

// The diagnostics middleware receives the URI but not the document version.
// Drop out-of-date publications before handing them to the language client.
class VersionedReader extends PortMessageReader {
  listen(callback) {
    return super.listen(message => {
      if (message.method === 'textDocument/publishDiagnostics' && message.params.version != null) {
        const { uri, version } = message.params;
        const document = vscode.workspace.textDocuments.find(d => d.uri.toString() === uri);
        if (!document || document.version !== version) return;
      }
      callback(message);
    });
  }
}

function startWorker(context, log) {
  const { port1, port2 } = new MessageChannel();
  const worker = new Worker(context.asAbsolutePath(join('dist', 'worker.js')), {
    workerData: { port: port2 },
    transferList: [port2],
    execArgv: [],
  });
  activeWorker = worker;
  worker.on('error', error => log.error('Language server worker failed', error));
  worker.once('exit', () => {
    if (activeWorker === worker) activeWorker = undefined;
    port1.close();
  });
  return { reader: new VersionedReader(port1), writer: new PortMessageWriter(port1) };
}

async function foldSpecifications(collapse) {
  const editor = vscode.window.activeTextEditor;
  if (editor?.document.languageId !== 'rattle') return;
  const result = await client.sendRequest('rattle/specifications', {
    textDocument: client.code2ProtocolConverter.asTextDocumentIdentifier(editor.document),
  });
  if (vscode.window.activeTextEditor !== editor || result?.version !== editor.document.version) return;
  if (collapse === undefined) {
    const line = editor.selection.active.line;
    if (editor.selections.length !== 1 || !result.blocks.some(([start, end]) => start <= line && line <= end)) {
      vscode.window.setStatusBarMessage('Rattle · Place one cursor on a condition or its header', 3000);
      return;
    }
    // Folding ranges suppress nested braces in conditions. VS Code chooses
    // the surrounding range, and restores the cursor to its header on fold.
    return vscode.commands.executeCommand('editor.toggleFold');
  }
  if (!result.lines.length) {
    vscode.window.setStatusBarMessage('Rattle · No multi-line specifications to fold', 3000);
    return;
  }
  await vscode.commands.executeCommand(collapse ? 'editor.fold' : 'editor.unfold', {
    levels: 1, direction: 'up', selectionLines: result.lines,
  });
}

// Virtual Rust documents are backed only by the bundled archive. A URI
// selects a key in this map and can never be used as a filesystem path.
async function registerSdk(context) {
  const bundled = async name => JSON.parse(await readFile(context.asAbsolutePath(join('dist', name)), 'utf8'));
  const locations = await bundled('sdk-locations.json');
  let files;
  context.subscriptions.push(vscode.workspace.registerTextDocumentContentProvider('rattle-sdk', {
    async provideTextDocumentContent(uri) {
      files ??= bundled('sdk-sources.json');
      const sources = await files;
      if (uri.authority || uri.query || !Object.hasOwn(sources, uri.path)) {
        throw vscode.FileSystemError.FileNotFound(uri);
      }
      return sources[uri.path];
    },
  }));
  return locations;
}

async function activate(context) {
  const selector = [{ language: 'rattle' }];
  const log = vscode.window.createOutputChannel('Rattle Language Server', { log: true });
  // Theme the output document. Keep the compiler stream plain for copying and accessibility.
  const output = vscode.window.createOutputChannel('Rattle Verification', 'rattle-verification');
  const status = vscode.languages.createLanguageStatusItem('rattle.analysis', selector);
  status.name = 'Rattle for Soroban';
  client = new LanguageClient('rattle', 'Rattle', async () => startWorker(context, log), {
    documentSelector: selector,
    middleware: {
      provideCodeLenses(document, token, next) {
        if (!vscode.workspace.isTrusted || document.uri.scheme !== 'file' || !document.uri.fsPath.endsWith('.rt')) return [];
        return next(document, token);
      },
    },
    initializationOptions: { sdkLocations: await registerSdk(context) },
    outputChannel: log,
    diagnosticCollectionName: 'rattle',
  });
  context.subscriptions.push(
    log, output, status,
    client.onDidChangeState(({ newState }) => {
      status.busy = newState === State.Starting;
      status.severity = newState === State.Stopped
        ? vscode.LanguageStatusSeverity.Warning : vscode.LanguageStatusSeverity.Information;
      if (newState === State.Running) {
        status.text = 'Rattle · Live checks';
        status.detail = 'Syntax and types. Run Verify Current Contract for formal proofs.';
      } else {
        status.text = status.busy ? 'Starting Rattle' : 'Rattle server stopped';
        status.detail = '';
      }
    }),
    vscode.commands.registerCommand('rattle.toggleConditions', () => foldSpecifications()),
    vscode.commands.registerCommand('rattle.foldSpecifications', () => foldSpecifications(true)),
    vscode.commands.registerCommand('rattle.unfoldSpecifications', () => foldSpecifications(false)),
    vscode.commands.registerCommand('rattle.restartServer', async () => {
      await client.stop();
      await client.start();
    }),
  );
  cancelProof = registerVerification(context, vscode, output);
  await client.start();
  registerConditions(context, vscode, client, log);
}

async function deactivate() {
  cancelProof?.();
  try { await client?.dispose(); }
  finally { await activeWorker?.terminate(); }
}

module.exports = { activate, deactivate };
