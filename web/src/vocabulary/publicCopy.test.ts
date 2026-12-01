// @vitest-environment node
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { ApiError } from '@cma/client';
import { refusalSentence, refusalSentences } from './errors';
import { progressDetail } from './steps';
import { signupSentence } from './needs';
import { wireEnumCopy } from '../../scripts/wire-enum-copy';
import { defineVocabulary } from './catalog';
import { effort, permission } from './agentSettings';

const forbidden =
  /\b(launch|revision|digest|idempotency|reconcile|retained|capability|ceiling|checkpoint|reach|fence|userservice|mib|millis)\b|\b[a-z]+_[a-z_]+\b/gi;
const visibleAttributes = new Set([
  'alt',
  'aria-label',
  'title',
  'placeholder',
  'description',
  'label',
]);

function visibleLiterals(source: string): readonly string[] {
  const file = ts.createSourceFile(
    'copy.tsx',
    source,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TSX,
  );
  const found: string[] = [];
  const scan = (node: ts.Node, visible = false) => {
    if (ts.isJsxText(node)) found.push(node.text);
    if (ts.isJsxAttribute(node)) {
      const attribute = node.name.getText(file);
      if (node.initializer !== undefined && attribute !== 'className')
        scan(node.initializer, visibleAttributes.has(attribute));
      return;
    }
    const literal =
      ts.isStringLiteral(node) ||
      ts.isNoSubstitutionTemplateLiteral(node) ||
      ts.isTemplateHead(node) ||
      ts.isTemplateMiddle(node) ||
      ts.isTemplateTail(node);
    if (
      literal &&
      (ts.isCaseClause(node.parent) ||
        (ts.isBinaryExpression(node.parent) &&
          [
            ts.SyntaxKind.EqualsEqualsEqualsToken,
            ts.SyntaxKind.ExclamationEqualsEqualsToken,
            ts.SyntaxKind.InKeyword,
          ].includes(node.parent.operatorToken.kind)))
    )
      return;
    if (literal && (visible || /\s/.test(node.text))) {
      if (!ts.isImportDeclaration(node.parent) && !ts.isExportDeclaration(node.parent))
        found.push(node.text);
    }
    const childVisible = visible || ts.isJsxExpression(node);
    ts.forEachChild(node, (child) => scan(child, childVisible));
  };
  scan(file);
  return found;
}

function sources(directory: string): readonly string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory()
      ? sources(join(directory, entry.name))
      : /\.(ts|tsx)$/.test(entry.name) && !entry.name.includes('.test.')
        ? [join(directory, entry.name)]
        : [],
  );
}

function renderedEnums(source: string): string[] {
  const name = 'copy.tsx';
  const options = { noLib: true, strict: true, jsx: ts.JsxEmit.Preserve };
  const host = ts.createCompilerHost(options, true);
  const file = ts.createSourceFile(name, source, ts.ScriptTarget.Latest, true);
  host.getSourceFile = (path) => (path === name ? file : undefined);
  const checker = ts.createProgram([name], options, host).getTypeChecker();
  const found: string[] = [];
  function visit(node: ts.Node) {
    if (
      ts.isJsxExpression(node) &&
      node.expression !== undefined &&
      (!ts.isJsxAttribute(node.parent) || visibleAttributes.has(node.parent.name.getText(file)))
    ) {
      found.push(...wireEnumCopy(node.expression, checker).map((token) => token.getText(file)));
    }
    ts.forEachChild(node, visit);
  }
  visit(file);
  return found;
}

describe('public vocabulary', () => {
  it('keeps ordinary visitor and creation literals free of wire words', () => {
    const failures = ['src/public', 'src/create']
      .flatMap(sources)
      .flatMap((path) =>
        visibleLiterals(readFileSync(path, 'utf8')).flatMap((copy) =>
          [...copy.matchAll(forbidden)].map((match) => `${path}: ${match[0]} in ${copy.trim()}`),
        ),
      );
    expect(failures).toEqual([]);
  });

  it('detects JSX text, expression branches, accessible labels and imperative error sentences', () => {
    const values = visibleLiterals(
      'const token = "failed_terminal"; const error = "Launch failed"; <><p>{busy ? "retry_ready" : "Ready"}</p><p>retained</p><button aria-label="checkpoint" className="input wire_class" onClick={() => setError("Launch denied")} /></>',
    );
    expect(
      values.flatMap((value) => [...value.matchAll(forbidden)].map((match) => match[0])),
    ).toEqual(['Launch', 'retry_ready', 'retained', 'checkpoint', 'Launch']);
  });

  it('detects API enum variables in visible JSX, even after aliasing or narrowing', () => {
    expect(
      renderedEnums(`
        declare const task: { status: 'working' | 'waiting_approval' };
        declare const busy: boolean;
        declare const permission: 'guarded' | 'autonomous';
        const { status: current } = task;
        <p>{current}</p>;
        <p>{busy && current}</p>;
        <p>{busy ? 'Working' : task.status}</p>;
        <button aria-label={\`Permission \${permission}\`} />;
        if (permission === 'guarded') <p>{permission}</p>;
      `),
    ).toEqual(['current', 'current', 'task.status', 'permission', 'permission']);
  });

  it('accepts mapped copy and wire values used for behavior and attributes', () => {
    expect(
      renderedEnums(`
        declare const state: 'paused' | 'pausing';
        declare function label(value: typeof state): string;
        <option value={state}>{label(state)}</option>;
        <button data-state={state} aria-label={label(state)} disabled={state === 'paused'} />;
        <p>{state === 'paused' ? 'Paused' : 'Pausing'}</p>;
      `),
    ).toEqual([]);
  });

  it('uses neutral fallbacks for unknown, malformed and inherited wire values', () => {
    const status = defineVocabulary({ waiting_approval: 'Needs approval' }, 'Unknown status');
    expect(status.label('waiting_approval')).toBe('Needs approval');
    for (const value of [undefined, null, 404, {}, '__proto__', 'constructor', '<html>']) {
      expect(status.fromWire(value)).toBe('Unknown status');
    }
    expect(effort.label('x_high')).toBe('Very high');
    expect(effort.fromWire('automatic')).toBe('Unknown reasoning effort');
    expect(permission.label('guarded')).toBe('Guarded');
    expect(permission.fromWire('automatic')).toBe('Unknown permission level');
    expect(refusalSentence(new ApiError(409, '<html>', 'unknown_refusal'))).toContain(
      'CMA could not confirm the result.',
    );
  });

  it.each(Object.entries(refusalSentences))(
    'maps typed refusal %s without exposing server prose',
    (code, sentence) => {
      expect(refusalSentence(new ApiError(409, 'unsafe Launch checkpoint', code))).toBe(sentence);
      expect([...sentence.matchAll(forbidden)]).toEqual([]);
    },
  );

  it('translates known progress details and never exposes unknown internal language', () => {
    expect(progressDetail('Launch work will be retried')).toBe('CMA will try this step again.');
    expect(progressDetail('checkpoint writer ready')).toBeUndefined();
    expect(progressDetail('Installing project software')).toBe('Installing project software');
    expect(progressDetail('')).toBeUndefined();
  });

  it('distinguishes invitation, open social/email and closed registration', () => {
    const base = {
      socialProviders: ['github', 'google', 'apple', 'unknown'],
      emailSignup: false,
      inviteCodeRequired: false,
      registerAvailable: true,
    };
    expect(signupSentence(base)).toContain('GitHub, Google, or Apple');
    expect(signupSentence({ ...base, inviteCodeRequired: true })).toContain('invitation code');
    expect(signupSentence({ ...base, registerAvailable: false })).toContain('not available');
    expect(signupSentence({ ...base, socialProviders: [], emailSignup: true })).toContain(
      'with email',
    );
  });
});
