// @vitest-environment node
import { RuleTester, type Rule } from 'eslint';
import tseslint from 'typescript-eslint';
import { describe, it } from 'vitest';

const rulePath = '../../scripts/eslint/require-action-handle.mjs';
const { default: rule }: { default: Rule.RuleModule } = await import(rulePath);

RuleTester.describe = describe;
RuleTester.it = it;

const tester = new RuleTester({
  languageOptions: { parser: tseslint.parser, parserOptions: { ecmaFeatures: { jsx: true } } },
});

function render(name: string, controls: string, setup = '') {
  return {
    name,
    filename: 'refresh.tsx',
    options: [['Refresh']],
    code: `
      import { ActionButton } from '../ui/actions/ActionButton';
      import { useAsyncAction } from '../ui/actions/useAsyncAction';
      import { useCallback } from 'react';
      import { readRecords, close } from './records';

      export function Refresh({ rows }) {
        const refresh = useCallback(readRecords, []);
        const handle = useAsyncAction({ execute: () => refresh() });
        ${setup}
        return <><ActionButton action={handle} />${controls}</>;
      }
    `,
  };
}

tester.run('require-action-handle', rule, {
  valid: [
    render('ordinary async click', '<button onClick={async () => { await close(); }} />'),
    render(
      'explicit prop replaces a spread handler',
      '<button {...{ onClick: refresh }} onClick={close} />',
    ),
    render(
      'later spread replaces a direct handler',
      '<button onClick={refresh} {...{ onClick: close }} />',
    ),
    render(
      'shared run and reconcile in spread props',
      '<form {...{ onSubmit: handle.run, onKeyDown: () => handle.reconcile() }} />',
    ),
    render(
      'synchronous click and shared shortcut in mapped JSX',
      '{rows.map(row => <button key={row.id} onClick={close} onKeyUp={handle.run} />)}',
    ),
    render(
      'a map used only for its side effects contributes no controls',
      '',
      'rows.map(row => <button key={row.id} onClick={refresh} />);',
    ),
  ],
  invalid: [
    render('static JSX spread', '<button {...{ onClick: () => refresh() }} />'),
    render(
      'aliased nested JSX spread',
      '<form {...forwarded} />',
      'const retry = refresh; const props = { onSubmit: retry }; const forwarded = { ...props };',
    ),
    render('later spread adds the bypass', '<button onClick={close} {...{ onClick: refresh }} />'),
    render(
      'inline map with an expression body',
      '{rows.map(row => <button key={row.id} onClick={() => refresh()} />)}',
    ),
    render(
      'inline map with a block body',
      '{rows.map(function (row) { return <button key={row.id} onClick={refresh} />; })}',
    ),
  ].map((test) => ({ ...test, errors: [{ messageId: 'bypass' }] })),
});
