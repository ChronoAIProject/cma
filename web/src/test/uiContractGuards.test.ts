// @vitest-environment node
import { Linter, type Rule } from 'eslint';
import tseslint from 'typescript-eslint';
import { describe, expect, it } from 'vitest';

type Options = Linter.RuleEntry;
type Rules = typeof rules;
const names = [
  'no-local-focus-recovery',
  'require-action-handle',
  'no-ad-hoc-live-region',
] as const;
const rules = Object.fromEntries(
  await Promise.all(
    names.map(async (name) => {
      const module: { default: Rule.RuleModule } = await import(`../../scripts/eslint/${name}.mjs`);
      return [name, module.default] as const;
    }),
  ),
);

function messages(name: keyof Rules, source: string, ...options: unknown[]) {
  const setting = ['error', ...options] as Options;
  const id = `ui-contracts/${name}`;
  return new Linter()
    .verify(
      source,
      {
        files: ['*.tsx'],
        languageOptions: {
          parser: tseslint.parser,
          parserOptions: { ecmaFeatures: { jsx: true } },
        },
        plugins: { 'ui-contracts': { rules } },
        rules: { [id]: setting },
      },
      'guard-fixture.tsx',
    )
    .map((message) => message.messageId ?? message.message);
}

const focus = (source: string, exceptions: unknown[] = []) =>
  messages('no-local-focus-recovery', source, { entries: [null], exceptions });
describe('no local focus recovery', () => {
  it.each([
    'document.getElementById("field")?.focus()',
    'window.document.querySelector("input")?.["focus"]()',
    'const field = document.querySelector("input"); const move = field.focus.bind(field); move()',
    'const field = document.querySelector("input"); queueMicrotask(() => field?.focus())',
  ])('rejects DOM focus in %s', (source) => {
    expect(focus(source)).toEqual(['focus']);
  });
  it.each([
    'document.addEventListener("keydown", onKey)',
    'const page = window; const event = "keyup"; page["addEventListener"]?.(event, onKey)',
    'const listen = document.addEventListener.bind(document); listen("keypress", onKey)',
  ])('rejects a browser-wide keyboard owner in %s', (source) => {
    expect(focus(source)).toEqual(['keyboard']);
  });
  it('allows a business focus method and a shadowed document', () => {
    expect(focus('function update(document) { document.focus(); model.focus() }')).toEqual([]);
  });
  it('bounds exceptions by enclosing function, symbol and call count', () => {
    const exception = { entry: 'Edit', sites: [{ symbol: 'focus', count: 1 }] };
    const handoff = 'document.getElementById("editor")?.focus()';
    expect(focus(`function Edit() { ${handoff} }`, [exception])).toEqual([]);
    expect(focus(`function Edit() { ${handoff}; ${handoff} }`, [exception])).toEqual(['focus']);
    expect(focus(`function Wrong() { ${handoff} }`, [exception])).toEqual(['stale', 'focus']);
  });
});

const action = (source: string, entries = ['Refresh']) =>
  messages('require-action-handle', source, entries);
const actionImports = `
  import { ActionButton as Action } from '../ui/actions/ActionButton';
  import { useAsyncAction as useAction } from '../ui/actions/useAsyncAction';
  import { refresh } from './records';
`;
const setup = 'const handle = useAction({ execute: refresh });';
describe('require action handle', () => {
  it('allows alias imports, a shared shortcut, a form and an unrelated synchronous control', () => {
    expect(
      action(`
      ${actionImports}
      export const Refresh = () => {
        ${setup}
        const shared = handle;
        return <form onSubmit={shared.run} onKeyDown={() => handle.reconcile()}>
          <Action action={shared} />
          <button onClick={() => close()}>Close</button>
        </form>;
      };
    `),
    ).toEqual([]);
  });
  it.each([
    ['const Action = () => null; return <Action action={handle} />', ['missing']],
    ['const unused = <Action action={handle} />; return <button />', ['missing']],
    ['return false && <Action action={handle} />', ['missing']],
    [
      'const visible = false; return visible ? <Action action={handle} /> : <button />',
      ['missing'],
    ],
    ['if (false) { return <Action action={handle} /> }; return <button />', ['missing']],
    ['return <Action action={{}} />', ['missing', 'handle']],
    ['return <Action action={handle} {...unknownProps} />', ['missing', 'handle']],
    [
      'return <><Action action={handle} /><Button onClick={refresh} /><button onClick={() => handle.run()} /></>',
      ['bypass', 'bypass'],
    ],
    [
      'const other = useAction({ execute: anotherRead }); return <form onSubmit={() => other.run()}><Action action={handle} /></form>',
      ['bypass'],
    ],
    [
      'const other = useAction({ execute: anotherRead }); return <form onSubmit={other.run}><Action action={handle} /></form>',
      ['bypass'],
    ],
    [
      'const run = handle.run; return <><Action action={handle} /><button onClick={run} /></>',
      ['bypass'],
    ],
  ] as const)('rejects %s', (body, expected) => {
    expect(action(`${actionImports} function Refresh() { ${setup} ${body} }`)).toEqual(expected);
  });
  it('checks every registered entry in the file', () => {
    expect(
      action(
        `${actionImports} function Refresh() { ${setup} return <Action action={handle} />; }
       export const Second = () => <button />;`,
        ['Refresh', 'Second'],
      ),
    ).toEqual(['missing']);
  });
});

const live = (source: string) => messages('no-ad-hoc-live-region', source, [null]);
describe('no ad hoc live region', () => {
  it.each([
    '<p role="status" />',
    '<p role={"alert"} />',
    '<p aria-live={loading ? "polite" : "off"} />',
    '<p {...{ role: "alert" }} />',
    '<p {...props} />',
    '<div aria-live="assertive"><AsyncStatus /></div>',
    '<Notice tone="info" />',
  ])('rejects a duplicate or uncertain owner in %s', (jsx) => {
    expect(live(`import { Alert as Notice } from '../ui/Alert'; const view = ${jsx};`)).toEqual([
      'owner',
    ]);
  });
  it('checks aliased static spreads and simple constants', () => {
    expect(
      live(`const role = 'status'; const props = { role }; const view = <p {...props} />;`),
    ).toEqual(['owner']);
  });
  it('rejects a recursive alias without overflowing the rule', () => {
    expect(live(`const role = flag ? 'status' : role; const view = <p role={role} />;`)).toEqual([
      'owner',
    ]);
  });
  it('allows explicit quiet elements, field errors, and the shared component', () => {
    expect(
      live(`
      import { Alert as Notice } from '../ui/Alert';
      const view = <><Notice tone="info" live={false} />
        <p aria-live="off" /><FormField error="Required" />
        <option value={option.value} /><AsyncStatus /></>;
    `),
    ).toEqual([]);
  });
});
