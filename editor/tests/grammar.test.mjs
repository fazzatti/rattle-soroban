import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import tm from 'vscode-textmate';
import oniguruma from 'vscode-oniguruma';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const wasm = await readFile(require.resolve('vscode-oniguruma/release/onig.wasm'));
await oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength));
const manifest = JSON.parse(await readFile(new URL('../package.json', import.meta.url)));
const registry = new tm.Registry({
  onigLib: Promise.resolve(oniguruma),
  loadGrammar: async scope => {
    const definition = manifest.contributes.grammars.find(g => g.scopeName === scope);
    assert.ok(definition, scope);
    const contents = await readFile(new URL('../' + definition.path, import.meta.url), 'utf8');
    return tm.parseRawGrammar(contents, definition.path);
  },
});
const grammar = await registry.loadGrammar('source.rattle');

const verification = await registry.loadGrammar('text.rattle-verification');

test('proof-only syntax stays distinct from executable calls and identifiers', () => {
  for (const name of ['cover', 'rejects', 'renews', 'invariant']) {
    assert.ok(scopes(name + ' { true }', name).includes('keyword.control.verification.rattle'));
    assert.ok(!scopes('let ' + name + ' = 0;', name).includes('keyword.control.verification.rattle'));
  }
  for (const name of ['sum', 'live_until', 'keys', 'burned', 'response']) {
    assert.ok(scopes(name + '(Balance)', name).includes('support.function.verification.rattle'));
  }
});

function scopes(code, word, syntax = grammar) {
  let stack = tm.INITIAL;
  for (const line of code.split('\n')) {
    const { ruleStack, tokens } = syntax.tokenizeLine(line, stack);
    stack = ruleStack;
    if (line.includes(word)) {
      const at = line.indexOf(word);
      return tokens.find(t => t.startIndex <= at && at < t.endIndex).scopes;
    }
  }
  throw new Error('Missing test word');
}

test('require_auth is a method in the body', () => {
  assert.ok(scopes('owner.require_auth();', 'require_auth').includes('entity.name.function.call.rattle'));
});

test('requires_auth has a dedicated scope in a specification', () => {
  assert.ok(scopes('requires_auth { owner }', 'requires_auth').includes('keyword.control.verification.rattle'));
});

test('the mathematical comparison operator is a single token', () => {
  assert.ok(scopes('ensures { result ≡ old(x) }', '≡').includes('keyword.operator.comparison.rattle'));
});

test('storage class names have a dedicated scope inside a rule', () => {
  assert.ok(scopes('modifies { instance[OWNER] }', 'instance').includes('support.type.storage.rattle'));
});

test('nested comments do not become syntax highlighting', () => {
  const rules = scopes('/* outer /* inner */\n ensures { true } */', 'ensures');
  assert.ok(rules.includes('comment.block.rattle'));
  assert.ok(!rules.includes('keyword.control.verification.rattle'));
});

test('raw strings can contain quotes and specification keywords', () => {
  const rules = scopes('let s = r##"my "quoted" ensures"##;', 'ensures');
  assert.ok(rules.includes('string.quoted.other.raw.rattle'));
  assert.ok(!rules.includes('keyword.control.verification.rattle'));
});

test('contractevent is highlighted in a declaration attribute', () => {
  assert.ok(scopes('#[contractevent(topics = ["Paid"])]', 'contractevent').includes('entity.name.function.attribute.rattle'));
});

test('Soroban SDK types are highlighted without Rust extensions', () => {
  assert.ok(scopes('fn f(env: Env, owner: Address)', 'Address').includes('support.type.soroban.rattle'));
});

test('postcondition bindings are scoped independently from types', () => {
  assert.ok(scopes('ensures { result == 1 }', 'result').includes('variable.language.rattle'));
});

test('named condition groups highlight the declared name', () => {
  assert.ok(scopes('conditions signed(owner: Address) {', 'signed').includes('entity.name.type.rattle'));
});

test('apply gets the same scope as other verification clauses', () => {
  assert.ok(scopes('apply { signed(admin) }', 'apply').includes('keyword.control.verification.rattle'));
});

test('the green pass marker leaves the condition text readable', () => {
  const line = '    ✓ L28   reads { instance[COUNT] }';
  assert.ok(scopes(line, '✓', verification).includes('markup.inserted.rattle'));
  assert.ok(scopes(line, 'L28', verification).includes('constant.language.line.rattle'));
  assert.ok(scopes(line, 'reads', verification).includes('keyword.control.verification.rattle'));
  assert.deepEqual(scopes(line, 'COUNT', verification), ['text.rattle-verification']);
});

test('a method status is separate from its name', () => {
  const line = '  ✓ increment             Verified';
  assert.ok(scopes(line, 'Verified', verification).includes('markup.inserted.rattle'));
  assert.ok(scopes(line, 'increment', verification).includes('entity.name.function.rattle'));
});

test('the failing source line is red even with a four-digit location', () => {
  const line = '    ✗ L1032  ensures { result > 0 }';
  assert.ok(scopes(line, 'ensures', verification).includes('markup.deleted.rattle'));
});

test('a full contract failure highlights the rejected source clause', () => {
  const line = '    Line 18   ensures { result == 1 }';
  assert.ok(scopes(line, 'result', verification).includes('markup.deleted.rattle'));
});

test('an undecided rule stays muted even when a string looks like a success marker', () => {
  const line = '    · L18   ensures { result == "✓ Verified" }';
  assert.deepEqual(scopes(line, '✓', verification), ['text.rattle-verification', 'comment.line.rattle']);
});

test('the legend styles no verdict independently of the failed marker', () => {
  const line = '    ✗ violated here   · no verdict';
  assert.ok(scopes(line, 'violated', verification).includes('markup.deleted.rattle'));
  assert.ok(scopes(line, 'no verdict', verification).includes('comment.line.rattle'));
});

test('expected and actual results are visually distinct without implying a second proof', () => {
  const line = '      Expected result  1\n      Actual result    2';
  assert.ok(scopes(line, 'Expected', verification).includes('constant.language.expected.rattle'));
  assert.ok(scopes(line, 'Actual', verification).includes('markup.deleted.rattle'));
});

test('a condition group and its application location use different styles', () => {
  const line = '    read_count(GUARDED) applied on line 56';
  assert.ok(scopes(line, 'read_count', verification).includes('entity.name.function.rattle'));
  assert.ok(scopes(line, 'line 56', verification).includes('comment.line.rattle'));
});

test('an external call heading does not imply the other contract passed', () => {
  const line = '  External calls (caller side only)';
  assert.deepEqual(scopes(line, 'External', verification), ['text.rattle-verification', 'markup.heading.rattle']);
});

test('a timeout is distinct from a failed condition', () => {
  const line = '  ? Verification timed out after 180 seconds.';
  assert.ok(scopes(line, 'timed out', verification).includes('markup.changed.rattle'));
});

test('the focused proof summary is colored in the verification channel alone', () => {
  const line = 'Verification complete for increment.';
  assert.ok(scopes(line, 'increment', verification).includes('markup.inserted.rattle'));
  assert.ok(!scopes(line, 'increment').includes('markup.inserted.rattle'));
});
