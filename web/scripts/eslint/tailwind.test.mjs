// @vitest-environment node
import { fileURLToPath } from 'node:url';
import { ESLint } from 'eslint';
import tseslint from 'typescript-eslint';
import { describe, expect, it } from 'vitest';
import { convertedFiles, tailwindConfig } from './tailwind.mjs';

const config = tailwindConfig();
const eslint = new ESLint({
  cwd: fileURLToPath(new URL('../../', import.meta.url)),
  overrideConfigFile: true,
  overrideConfig: [
    {
      ...config,
      languageOptions: {
        parser: tseslint.parser,
        parserOptions: { ecmaFeatures: { jsx: true } },
      },
    },
  ],
});

async function rulesFor(code) {
  const [result] = await eslint.lintText(code, { filePath: config.files[0] });
  expect(result.fatalErrorCount).toBe(0);
  return [...new Set(result.messages.map(({ ruleId }) => ruleId))];
}
const inAttribute = (classes) => rulesFor(`<i className="${classes}" />;`);

it('checks the files that Tailwind reads', () => {
  expect(convertedFiles("@source '../ui/Button.tsx';\n@source not inline('table');")).toEqual([
    'src/ui/Button.tsx',
  ]);
});

describe('accepts', () => {
  it.each([
    'flex h-10 px-3.5 text-14 text-label-primary',
    'border border-l3 hover:border-l4',
    'data-[placement=top]:mb-2',
    'max-h-[calc(100dvh-64px)] pb-[env(safe-area-inset-bottom)]',
    'grid grid-cols-[auto_1fr]',
    'z-overlay rotate-180 opacity-0',
  ])('%s', async (classes) => {
    expect(await inAttribute(classes)).toEqual([]);
  });

  it('typed variants, a forwarded placement and joined constants', async () => {
    expect(
      await rulesFor(`
        const sizeClasses = { sm: { shape: 'h-8', icon: 'w-8' } } as const;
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
          </i>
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
  ])('a class name that lint cannot read: %s', async (code) => {
    expect(await rulesFor(code)).toContain('class-names/source');
  });

  it.each(['h-8', 'bg-primary', 'hover:p-2', 'text-12'])(
    'a placement that restyles the control: %s',
    async (classes) => {
      expect(await rulesFor(`<Button placement="${classes}" />;`)).toContain(
        'tailwind-placement/no-restricted-classes',
      );
      expect(await rulesFor(`const rowPlacementClass = '${classes}';`)).toContain(
        'tailwind-placement/no-restricted-classes',
      );
    },
  );

  it('a placement from a constant without the placement name', async () => {
    expect(await rulesFor('<Button placement={rowClass} />;')).toContain('class-names/source');
  });
});
