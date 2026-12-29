import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join, posix } from 'node:path';
import tailwind from 'eslint-plugin-better-tailwindcss';
// Tailwind does not promise to keep this function. package.json pins the exact version, and
// tailwind.test.mjs fails if an update changes what it returns.
import { __unstable__loadDesignSystem as loadDesignSystem } from 'tailwindcss';
import classNameSource from './class-name-source.mjs';
import placementDefaults from './placement-defaults.mjs';
import { placementUtilities } from './placement-utilities.mjs';

/*
 * These rules catch mistakes, not somebody who works around them. Known gaps: a class name made in
 * `.map()`, `classList.add()`, a constant inside a style, a child's size as in `*:w-10`, a second
 * class property beside `placement`, and a line without a color such as `border` or `ring-2`.
 */

const root = fileURLToPath(new URL('../../', import.meta.url));
const entry = 'src/styles/app.css';
const css = readFileSync(join(root, entry), 'utf8');
/** What a placement may set, without margins, and what sets such a property among others. */
const { layout, position, touching } = placementUtilities(
  await loadDesignSystem(css, { base: join(root, posix.dirname(entry)) }),
);
const strings = [{ type: 'strings' }, { type: 'objectValues' }];

/** The argument that holds a placement, for each builder that converted files call. */
const builders = { buttonClassName: 3 };

/** React Aria names the side of an overlay with a `placement` of its own. */
const sides = ['top', 'bottom', 'left', 'right', 'start', 'end'].flatMap((side) => [
  side,
  ...(/top|bottom/.test(side) ? ['left', 'right', 'start', 'end'] : ['top', 'bottom']).map(
    (align) => `${side} ${align}`,
  ),
]);

/*
 * Where class names stand. The plugin compares a pattern with the whole name. class-names/source
 * refuses every other place.
 */
const classSelectors = [
  { kind: 'attribute', name: '.*[cC]lass(?:es|Name)?', match: strings },
  { kind: 'variable', name: '.*[cC]lass(?:es)?', match: strings },
];
const placementSelectors = [
  { kind: 'attribute', name: 'placement|.*Placement', match: strings },
  { kind: 'variable', name: '.*[pP]lacementClass(?:es)?', match: strings },
  ...Object.entries(builders).map(([name, targetArgument]) => ({
    kind: 'callee',
    name,
    targetArgument,
    match: strings,
  })),
];

/** Classes that sheets of unconverted pages still select on a converted component. */
const legacyHooks = ['^button$'];

/** Where the utility starts, after any variants. */
const at = '(?:^|:)';

const variants = '(?:[\\w-]+(?:\\[[^\\]]*\\])?(?:/[\\w-]+)?:)*';
/** The arbitrary values that rule 2 of the frontend rules allows. */
const allowed = [
  '(?:auto-cols|auto-rows|grid-cols|grid-rows)-\\[[^\\]]*\\]',
  '(?:(?:min-|max-)?[wh]|size|basis)-\\[calc\\([^\\]]*(?:%|v[hwi]|cq[hwi]|lh|var\\()[^\\]]*\\]',
  '[\\w-]+-\\[[^\\]]*env\\(safe-area-inset-[^\\]]*\\]',
].join('|');
const restricted = [
  {
    pattern: `${at}(?!(?:${allowed})$)[^:[\\]]*\\[[^\\]]*\\]$`,
    message:
      'Use a step of the theme. Only grid templates, relative calc() sizes and safe areas may be arbitrary.',
  },
  {
    pattern: '(?<!(?:data|aria)-)\\[[^\\]]*\\]:',
    message: 'Use a named variant, or a data-[…] or aria-[…] state.',
  },
  { pattern: '-\\(--', message: 'Add the value to the theme and use its name.' },
  {
    pattern: `${at}-?(?:z|duration|delay|leading|rotate(?!-(?:45|90|180)$)|skew|scale(?:-[xyz])?|opacity(?!-(?:0|100)$))-\\d`,
    message: 'Use a named step of the theme.',
  },
  {
    pattern: `${at}(?:border(?:-[trblxyse])?|outline|outline-offset|divide-[xy])-(?![012]$)\\d`,
    message: 'Lines are 1 or 2 pixels wide.',
  },
  {
    pattern: `${at}(?:bg|text|border|outline|fill|stroke|shadow|divide|decoration|caret|accent)-[\\w-]+/`,
    message: 'Use a color of the theme as it is.',
  },
  {
    pattern: `${at}(?:border(?:-[trblxyse])?|divide|outline|ring|decoration)-current$`,
    message: 'Use a line color of the theme.',
  },
  {
    pattern: `${at}base:(?!(?:${position})$)`,
    message:
      'base: is only for what a placement may change except margins, and stands directly before the utility. Let the parent set a distance, with gap.',
  },
  { pattern: `${at}(?:min-|max-)?h-screen$`, message: 'Use dvh, which excludes mobile toolbars.' },
  { pattern: '(?:^|:)!|!$', message: 'Utilities need no !important.' },
];

/** The files and globs Tailwind reads. A file is converted once `app.css` lists it. */
export function convertedFiles(css) {
  return [...css.matchAll(/^@source '([^']+)';$/gm)].map(([, path]) =>
    posix.join(posix.dirname(entry), path),
  );
}

export function tailwindConfig() {
  return {
    files: convertedFiles(css),
    ignores: ['**/*.test.*'],
    plugins: {
      tailwind,
      // A second instance, because one rule cannot hold two sets of options.
      'tailwind-placement': tailwind,
      'class-names': {
        rules: { source: classNameSource, 'placement-defaults': placementDefaults },
      },
    },
    settings: {
      'better-tailwindcss': {
        entryPoint: entry,
        cwd: root,
        selectors: [...classSelectors, ...placementSelectors],
      },
    },
    rules: {
      'class-names/source': ['error', { builders, sides }],
      'class-names/placement-defaults': [
        'error',
        { restrict: `^(?!.*\\bbase:)${variants}(?:${touching})$` },
      ],
      'tailwind/no-unknown-classes': ['error', { selectors: classSelectors, ignore: legacyHooks }],
      'tailwind-placement/no-unknown-classes': [
        'error',
        {
          selectors: placementSelectors,
          // class-names/source accepts these words only as one exact value of React Aria.
          ignore: ['^(?:top|bottom|left|right|start|end)$'],
        },
      ],
      'tailwind/no-concatenated-classes': 'error',
      'tailwind/no-conflicting-classes': 'error',
      'tailwind/no-duplicate-classes': 'error',
      'tailwind/no-deprecated-classes': 'error',
      'tailwind/no-unnecessary-whitespace': 'error',
      'tailwind/enforce-consistent-class-order': ['error', { order: 'official' }],
      'tailwind/no-restricted-classes': ['error', { restrict: restricted }],
      'tailwind-placement/no-restricted-classes': [
        'error',
        {
          selectors: placementSelectors,
          restrict: [
            {
              pattern: `^(?!${variants}(?:${layout})$|(?:top|bottom|left|right|start|end)$)`,
              message:
                'A caller may only place a shared control: margin, grid, flex, inset or width.',
            },
          ],
        },
      ],
    },
  };
}
