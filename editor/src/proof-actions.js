// Keep the visible result tied to one saved version and one invocation.
// Selection and editing are asynchronous even before the prover starts.
const { basename } = require('node:path');
const { readFile } = require('node:fs/promises');
const compiler = require('./verify');
const { unavailable, currentTarget, proofIsCurrent } = compiler;

async function selectReceipt(vscode) {
  const selected = await vscode.window.showOpenDialog({
    title: 'Select a Rattle receipt.json', canSelectMany: false, filters: { 'Proof receipt': ['json'] },
  });
  if (!selected?.length) return undefined;
  if (selected[0].scheme !== 'file') throw new Error('Choose a local receipt.');
  const path = selected[0].fsPath;
  // Match the selected proof profile and emission goal. The compiler rebuilds both
  // specifications and validates the full evidence directory.
  const receipt = JSON.parse(await readFile(path, 'utf8'));
  return { path, profile: receipt.inventory?.profile, goal: receipt.inventory?.optimization };
}

function registerVerification(context, vscode, output) {
  let proof;
  let verifiedDocument;

  function invalidate(document) {
    if (verifiedDocument !== document) return;
    verifiedDocument = undefined;
    output.clear();
    output.appendLine('The previous result is out of date. Verify the saved contract again.');
  }

  async function verifyCurrent(target, action) {
    const document = vscode.window.activeTextEditor?.document;
    const reason = unavailable(document, vscode.workspace.isTrusted);
    if (reason || proof) {
      void vscode.window.showWarningMessage(reason || 'A Rattle verification is already running.');
      return 'unavailable';
    }
    if (target !== undefined && !currentTarget(document, target)) {
      void vscode.window.showWarningMessage('This verification link is out of date. Select Verify on the current function.');
      return 'unavailable';
    }
    const version = document.version;
    const path = document.uri.fsPath;
    const scope = target ? `${target.name} in ${basename(path)}` : basename(path);
    const title = `Verifying ${scope}`;
    const controller = new AbortController();
    proof = controller;
    try {
      let baseline;
      if (action === 'compare') {
        baseline = await selectReceipt(vscode);
        controller.signal.throwIfAborted();
        if (!baseline) return 'cancelled';
      }
      const binary = await compiler.findCompiler(vscode.workspace.getConfiguration('rattle').get('compilerPath'));
      controller.signal.throwIfAborted();
      if (!binary) {
        const action = 'Installation guide';
        void vscode.window.showWarningMessage(
          'Install the Rattle compiler to run proofs, or set rattle.compilerPath.', action,
        ).then(choice => {
          if (choice === action) {
            void vscode.env.openExternal(vscode.Uri.parse('https://github.com/fazzatti/rattle-soroban#quick-start'));
          }
        });
        return 'unavailable';
      }
      if (!proofIsCurrent(document, version)) {
        void vscode.window.showWarningMessage('The file changed. Verify the saved version again.');
        return 'stale';
      }
      verifiedDocument = document;
      output.clear();
      output.show(true);
      return await vscode.window.withProgress({
        title, location: vscode.ProgressLocation.Notification, cancellable: true,
      }, async (_, token) => {
        const cancel = token.onCancellationRequested(() => controller.abort());
        try {
          const fresh = () => verifiedDocument === document && proofIsCurrent(document, version);
          const code = await compiler.verify(binary, path, chunk => {
            if (!controller.signal.aborted && fresh()) output.append(chunk);
          }, controller.signal, target?.name, !!action, baseline);
          // A close event can win a race with the child's abort callback.
          controller.signal.throwIfAborted();
          if (!fresh()) {
            output.clear();
            output.appendLine('\nThe file changed during verification. Verify the saved version again.');
            void vscode.window.showWarningMessage('Rattle verification is out of date. Save and verify again.');
            return 'stale';
          }
          if (code !== 0) {
            void vscode.window.showErrorMessage(`Verification failed for ${scope}. See Rattle Verification for details.`);
            return 'failed';
          }
          void vscode.window.showInformationMessage(`Verified ${scope}.`);
          return 'verified';
        } finally {
          cancel.dispose();
        }
      });
    } catch (error) {
      verifiedDocument = undefined;
      output.clear();
      if (controller.signal.aborted || error.name === 'AbortError') {
        output.appendLine('Verification cancelled.');
        return 'cancelled';
      }
      void vscode.window.showErrorMessage(`Rattle could not start verification. ${error.message}`);
    } finally {
      proof = undefined;
    }
    return 'unavailable';
  }

  context.subscriptions.push(
    vscode.workspace.onDidChangeTextDocument(({ document, contentChanges }) => {
      if (contentChanges.length) invalidate(document);
    }),
    vscode.workspace.onDidCloseTextDocument(document => invalidate(document)),
    vscode.commands.registerCommand('rattle.verify', () => verifyCurrent()),
    vscode.commands.registerCommand('rattle.explain', () => verifyCurrent(undefined, 'explain')),
    vscode.commands.registerCommand('rattle.compare', () => verifyCurrent(undefined, 'compare')),
    vscode.commands.registerCommand('rattle.verifyFunction', target => verifyCurrent(target ?? null)),
  );
  return () => proof?.abort();
}

module.exports = { registerVerification };
