// @vitest-environment node
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { Scanner } from '@tailwindcss/oxide';
import { ESLint } from 'eslint';
import { compile } from 'tailwindcss';
import tseslint from 'typescript-eslint';
import { describe, expect, it } from 'vitest';
import { convertedFiles, tailwindConfig } from './tailwind.mjs';

const config = tailwindConfig();
const lintWith = (rules) =>
  new ESLint({
    cwd: fileURLToPath(new URL('../../', import.meta.url)),
    overrideConfigFile: true,
    overrideConfig: [
      {
        ...config,
        rules,
        languageOptions: {
          parser: tseslint.parser,
          parserOptions: { ecmaFeatures: { jsx: true } },
        },
      },
    ],
  });
const eslint = lintWith(config.rules);

async function rulesFor(code) {
  const [result] = await eslint.lintText(code, { filePath: config.files[0] });
  expect(result.fatalErrorCount).toBe(0);
  return [...new Set(result.messages.map(({ ruleId }) => ruleId))];
}
const styles = new URL('../../src/styles/', import.meta.url);
const theme = readFileSync(new URL('app.css', styles), 'utf8');
const compileTheme = () => compile(theme, { base: fileURLToPath(styles) });
const inAttribute = (classes) => rulesFor(`<i className="${classes}" />;`);

it('checks the files that Tailwind reads', () => {
  expect(convertedFiles("@source '../ui/Button.tsx';\n@source not inline('table');")).toEqual([
    'src/ui/Button.tsx',
  ]);
});

it('names every screen width in the same unit', () => {
  const widths = [...theme.matchAll(/--breakpoint-[\w-]+: ([^;]+);/g)].map(([, width]) => width);
  expect(widths).not.toEqual([]);
  // Tailwind sorts them by unit before it sorts them by size.
  expect(widths.filter((width) => !/^\d+px$/.test(width))).toEqual([]);
});

it('gives a default no strength, also with a state or a screen width before it', async () => {
  const { build } = await compileTheme();
  const sheet = build(['base:w-10', 'hover:base:w-9', 'max-sidebar:base:w-11', 'w-full']);
  const selectors = sheet.split('\n').filter((line) => /^\s*[.:].*\{$/.test(line));
  const defaults = selectors.filter((line) => line.includes('base'));
  expect(defaults).toHaveLength(3);
  // Everything stands inside :where(), so nothing after it adds strength.
  for (const line of defaults) expect(line.trim()).toMatch(/^:where\(\..*\) \{$/);
  expect(selectors.map((line) => line.trim())).toContain('.w-full {');
});

/*
 * Tailwind reads the whole text of a file. A word in a comment or a name in code that is also a
 * utility becomes a global class, and an unconverted page may use that name for its own class.
 */
describe('generates only the classes that lint reads', () => {
  // Reports every class it reads, with the class as the message.
  const reader = lintWith({
    'tailwind/no-restricted-classes': ['error', { restrict: [{ pattern: '^.*$', message: '$0' }] }],
  });
  /** The words that still add a rule once all classes known to lint are in the sheet. */
  async function strayClasses(results, words) {
    const { build } = await compileTheme();
    let sheet = build(results.flatMap(({ messages }) => messages.map(({ message }) => message)));
    return words.filter((word) => {
      const previous = sheet;
      sheet = build([word]);
      return sheet !== previous;
    });
  }

  it('from the converted files', async () => {
    const { sources } = await compileTheme();
    const words = new Scanner({ sources }).scan();
    expect(words).not.toEqual([]);
    expect(await strayClasses(await reader.lintFiles(config.files), words)).toEqual([]);
  });

  it.each([
    ['a comment', '/** A fixed box. */'],
    ['a name in code', 'const state = { fixed: true };'],
  ])('and finds one from %s', async (_, code) => {
    const content = `${code} <i className="flex" />;`;
    const words = new Scanner({}).scanFiles([{ content, extension: 'tsx' }]);
    const results = await reader.lintText(content, { filePath: config.files[0] });
    expect(await strayClasses(results, words)).toEqual(['fixed']);
  });
});

describe('accepts', () => {
  it.each([
    'flex h-10 px-3.5 text-14 text-label-primary',
    'border border-l3 hover:border-l4',
    'data-[placement=top]:mb-2',
    'max-h-[calc(100dvh-64px)] pb-[env(safe-area-inset-bottom)]',
    'grid grid-cols-[auto_1fr]',
    'z-overlay rotate-180 opacity-0',
    'base:w-10 max-sidebar:base:w-11',
  ])('%s', async (classes) => {
    expect(await inAttribute(classes)).toEqual([]);
  });

  it('typed variants, a forwarded placement and joined constants', async () => {
    expect(
      await rulesFor(`
        const sizeClasses = { sm: { shape: 'h-8', icon: 'base:w-8' } } as const;
        const baseClass = 'inline-flex';
        function controlClassName(size, wide, placement) {
          return [baseClass, sizeClasses[size].shape, wide ? sizeClasses[size].icon : undefined, placement]
            .filter(Boolean)
            .join(' ');
        }
        const View = ({ size, placement }) => (
          <i className={controlClassName(size, true, placement)}>
            <b className={size ? 'flex' : undefined} />
            <Button placement="mt-2 max-tablet:w-full" />
            <a className={buttonClassName('outline', 'md', false, 'mt-2 w-full')} />
          </i>
        );
      `),
    ).toEqual([]);
  });

  it.each([
    '<Tooltip placement="top end" />;',
    "const Tip = ({ placement = 'top start' }) => <Tooltip placement={placement} />;",
    "useOverlayPosition({ placement: 'bottom start' });",
  ])("React Aria's own placement: %s", async (code) => {
    expect(await rulesFor(code)).toEqual([]);
  });

  it.each([
    'const View = (props) => <i {...props} className="flex" />;',
    'const View = (props) => <Button {...props} placement="mt-2" />;',
    'const View = ({ className, ...rest }) => <i className={className} {...rest} />;',
  ])('a spread that brings no class: %s', async (code) => {
    expect(await rulesFor(code)).toEqual([]);
  });

  it('a style that is measured at run time', async () => {
    expect(await rulesFor('<i style={{ width, left: `${x}px` }} />;')).toEqual([]);
    expect(await rulesFor('<i style={position.style} />;')).toEqual([]);
  });

  it.each([
    "import './styles/base.css';",
    "import '../styles/landing-palette.css';",
    "import '@xyflow/react/dist/style.css';",
  ])('a sheet for what has no class of ours: %s', async (code) => {
    expect(await rulesFor(code)).toEqual([]);
  });

  it('a utility beside a placement that only looks like one of its own', async () => {
    expect(
      await rulesFor(
        'const View = ({ placement }) => <i className={`inline-flex flex-col ${placement}`} />;',
      ),
    ).toEqual([]);
  });

  it('a width of its own on a child of the element that takes the placement', async () => {
    expect(
      await rulesFor(`
        const iconClass = 'w-4 flex-none';
        const View = ({ placement }) => (
          <Button placement={placement}><b className={iconClass} /></Button>
        );
      `),
    ).toEqual([]);
  });
});

describe('refuses', () => {
  const unknown = 'tailwind/no-unknown-classes';
  const restricted = 'tailwind/no-restricted-classes';
  it.each([
    ['a class that does not exist', 'flex card-title', unknown],
    ['a spacing step outside the theme', 'p-13', unknown],
    ['a text color used as a border', 'border-label-secondary', unknown],
    ['a color of the default theme', 'bg-red-500', unknown],
    ['an arbitrary size', 'p-[13px]', restricted],
    ['a calculation without a relative part', 'w-[calc(10px+3px)]', restricted],
    ['a calculated text size', 'text-[calc(1vw+12px)]', restricted],
    ['a literal color', 'bg-[#fff]', restricted],
    ['an arbitrary property', '[color:red]', restricted],
    ['a raw variable', 'bg-(--dsw-alias-bg-base)', restricted],
    ['an arbitrary selector', '[&_svg]:flex', restricted],
    ['a bare layer number', 'z-37', restricted],
    ['a bare duration', 'duration-200', restricted],
    ['a bare opacity', 'opacity-55', restricted],
    ['a thick line', 'border-4', restricted],
    ['a mixed color', 'bg-primary/50', restricted],
    ['a line in the color of the text', 'border border-t-current', restricted],
    ['a class that app.css excludes', 'table', unknown],
    ['a default for a color', 'base:bg-primary', restricted],
    ['a default for a border', 'base:border', restricted],
    ['a default for a margin', 'base:mt-2', restricted],
    ['a default before a state', 'base:hover:w-10', restricted],
    ['an important utility', 'flex!', restricted],
    ['two values for one property', 'p-2 p-4', 'tailwind/no-conflicting-classes'],
    ['a repeated class', 'flex flex', 'tailwind/no-duplicate-classes'],
    ['unsorted classes', 'p-2 flex', 'tailwind/enforce-consistent-class-order'],
  ])('%s', async (_, classes, rule) => {
    expect(await inAttribute(classes)).toContain(rule);
  });

  it.each([
    "const rowClass = 'p-13';",
    "const rowClasses = { wide: 'p-13' };",
    "const rowClasses = { wide: { icon: 'p-13' } } as const;",
    'const rowClass = `flex ${otherClass} p-13`;',
    "<Row iconClassName='p-13' />;",
    "<Row rowClass='p-13' />;",
    "<Row rowClasses='p-13' />;",
  ])('a wrong class in %s', async (code) => {
    expect(await rulesFor(code)).toContain(unknown);
  });

  it.each(['<i className={`p-${size}`} />;', "<i className={'p-' + size} />;"])(
    'a class name built from strings: %s',
    async (code) => {
      expect((await rulesFor(code)).length).toBeGreaterThan(0);
    },
  );

  it.each([
    '<i className={styles.row} />;',
    '<i className={row} />;',
    "<i className={['flex', wide].join(' ')} />;",
    "function rowClassName() { return 'flex'; }",
    "const className = 'p-13 card-title'; <i className={className} />;",
    "const placement = 'h-8 bg-primary'; <Button placement={placement} />;",
    "const View = ({ className = 'p-13' }) => <i className={className} />;",
    "const View = ({ rowClass = 'p-13' }) => <i className={rowClass} />;",
    "let rowClass; rowClass = 'p-13';",
    "const [rowClass] = useState('p-13');",
    "createElement('i', { className: 'p-13' });",
    "import { rowClass as className } from './Row';",
    'const { row: className } = names; <i className={className} />;',
    'const View = ({ row: rowClass }) => <i className={rowClass} />;',
    "import { rowClassName } from './Row';",
    'const View = ({ rowClassName }) => <i className={rowClassName(true)} />;',
    "<i className={rowClassName('p-13')} />;",
    "import { rowClass } from './Row';",
  ])('a class name that lint cannot read: %s', async (code) => {
    expect(await rulesFor(code)).toContain('class-names/source');
  });

  it.each([
    "import rowStyles from './Row.module.css';",
    "import './Row.css';",
    "import('./Row.css');",
    "export * from './Row.css';",
  ])('a sheet in a converted file: %s', async (code) => {
    expect(await rulesFor(code)).toContain('class-names/source');
  });

  it.each([
    '<i style={{ padding: 13 }} />;',
    "<i style={{ width, color: '#f00' }} />;",
    'const row = { zIndex: 37 }; <i style={row} />;',
    "<i style={wide ? { display: 'contents' } : undefined} />;",
    "<i style={wide && { display: 'contents' }} />;",
    '<i style={{ height: open ? height : 0 }} />;',
  ])('a style that is known in advance: %s', async (code) => {
    expect(await rulesFor(code)).toContain('class-names/source');
  });

  it.each([
    'const View = (props) => <i {...props} />;',
    'const View = (props) => <i className="flex" {...props} />;',
    'const View = ({ wide, ...rest }) => <i className="flex" {...rest} />;',
  ])('a spread that could bring a class: %s', async (code) => {
    expect(await rulesFor(code)).toContain('class-names/source');
  });

  it.each([
    'const View = ({ placement }) => <i className={`w-10 ${placement}`} />;',
    "const wideClass = 'max-tablet:w-full'; const View = ({ placement }) => <i className={`${wideClass} ${placement}`} />;",
    "const sizeClasses = { sm: { icon: 'size-8' } }; const View = ({ size, placement }) => <i className={`${sizeClasses[size].icon} ${placement ?? ''}`} />;",
    'const View = ({ placement }) => <Button placement={`w-full ${placement}`} />;',
    'const View = ({ placement }) => { const allClass = `flex ${placement}`; return <i className={`w-10 ${allClass}`} />; };',
    'const View = ({ placement }) => <i className={`container ${placement}`} />;',
    'const View = ({ placement }) => <i className={`inline-10 ${placement}`} />;',
    'const View = ({ placement }) => <i className={`mbs-2 ${placement}`} />;',
    'const View = ({ placement }) => <i className={`flex-2 ${placement}`} />;',
  ])('a default that a placement could not change: %s', async (code) => {
    expect(await rulesFor(code)).toContain('class-names/placement-defaults');
  });

  it.each(['h-8', 'bg-primary', 'hover:p-2', 'text-12', 'block-8', 'flex-col'])(
    'a placement that restyles the control: %s',
    async (classes) => {
      expect(await rulesFor(`<Button placement="${classes}" />;`)).toContain(
        'tailwind-placement/no-restricted-classes',
      );
      expect(await rulesFor(`const rowPlacementClass = '${classes}';`)).toContain(
        'tailwind-placement/no-restricted-classes',
      );
      expect(
        await rulesFor(`<a className={buttonClassName('outline', 'md', false, '${classes}')} />;`),
      ).toContain('tailwind-placement/no-restricted-classes');
    },
  );

  it.each(['card-title', 'top mt-2', 'top middle'])(
    'a placement that is neither ours nor of React Aria: %s',
    async (classes) => {
      expect((await rulesFor(`<Button placement="${classes}" />;`)).length).toBeGreaterThan(0);
    },
  );

  it('a placement from a constant without the placement name', async () => {
    expect(await rulesFor('<Button placement={rowClass} />;')).toContain('class-names/source');
  });
});
