// Cache by buffer revision. Moving the caret never issues a server request,
// edits text or starts a proof. Split views keep independent active lines.
function decorations(editor, hints, mode) {
  if (mode === 'off' || !hints) return [];
  const line = editor.selection.active.line;
  const visible = mode === 'all'
    ? hints
    : hints.filter(({ start, end, header: [first, last] }) =>
      (first <= line && line <= last) || (start <= line && line <= end));
  return visible.map(({ end, text }) => {
    const range = editor.document.lineAt(end).range;
    return {
      range: range.with(range.end, range.end),
      renderOptions: { after: { contentText: text } },
    };
  });
}

function registerConditions(context, vscode, client, log) {
  const { window, workspace } = vscode;
  const style = window.createTextEditorDecorationType({
    rangeBehavior: vscode.DecorationRangeBehavior.ClosedClosed,
    after: {
      color: new vscode.ThemeColor('editorCodeLens.foreground'),
      fontStyle: 'italic',
      margin: '0 0 0 1.75em',
    },
  });
  const buffers = new Map();
  const mode = doc => workspace.getConfiguration('rattle', doc).get('conditionHints', 'active');

  function render(editor) {
    const doc = editor.document;
    if (doc.languageId !== 'rattle') return;
    const data = buffers.get(doc)?.data;
    const hints = data?.version === doc.version ? data.hints : undefined;
    editor.setDecorations(style, decorations(editor, hints, mode(doc)));
  }

  function forget(doc) {
    clearTimeout(buffers.get(doc)?.timer);
    buffers.delete(doc);
  }

  async function load(doc, entry) {
    if (buffers.get(doc) !== entry || doc.isClosed || !client.isRunning()) return;
    try {
      const data = await client.sendRequest('rattle/specifications', {
        textDocument: client.code2ProtocolConverter.asTextDocumentIdentifier(doc),
      });
      if (buffers.get(doc) !== entry || data?.version !== doc.version) return;
      entry.data = data;
      for (const editor of window.visibleTextEditors) {
        if (editor.document === doc) render(editor);
      }
    } catch (error) {
      if (buffers.get(doc) === entry) log.warn('Could not load condition hints', error);
    }
  }

  function refresh() {
    const editors = window.visibleTextEditors.filter(e => e.document.languageId === 'rattle');
    const visible = new Set(editors.map(e => e.document));
    for (const doc of buffers.keys()) {
      if (!visible.has(doc)) forget(doc);
    }
    for (const editor of editors) {
      const doc = editor.document;
      if (mode(doc) === 'off') {
        forget(doc);
      } else if (buffers.get(doc)?.version !== doc.version) {
        forget(doc);
        const entry = { version: doc.version };
        buffers.set(doc, entry);
        entry.timer = setTimeout(() => load(doc, entry), 100);
      }
      render(editor);
    }
  }

  function clear() {
    for (const doc of buffers.keys()) forget(doc);
  }

  context.subscriptions.push(
    style, { dispose: clear },
    window.onDidChangeTextEditorSelection(({ textEditor }) => render(textEditor)),
    window.onDidChangeVisibleTextEditors(refresh),
    workspace.onDidChangeTextDocument(({ document }) => {
      if (document.languageId === 'rattle') refresh();
    }),
    workspace.onDidCloseTextDocument(forget),
    workspace.onDidChangeConfiguration(e => {
      if (e.affectsConfiguration('rattle.conditionHints')) refresh();
    }),
    client.onDidChangeState(() => {
      clear();
      if (client.isRunning()) refresh();
      else window.visibleTextEditors.forEach(render);
    }),
  );
  refresh();
}

module.exports = { decorations, registerConditions };
