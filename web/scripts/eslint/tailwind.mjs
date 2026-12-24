import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { posix } from 'node:path';
import tailwind from 'eslint-plugin-better-tailwindcss';
import classNameSource from './class-name-source.mjs';

const entry = 'src/styles/app.css';
const strings = [{ type: 'strings' }, { type: 'objectValues' }];

/** Classes that sheets of unconverted pages still select on a converted component. */
const legacyHooks = ['^button$'];

/** Where the utility starts, after any variants. */
const at = '(?:^|:)';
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
  { pattern: `${at}(?:min-|max-)?h-screen$`, message: 'Use dvh, which excludes mobile toolbars.' },
  { pattern: '(?:^|:)!|!$', message: 'Utilities need no !important.' },
];

const layout = [
  'm[trblxyse]?-\\S+',
  '(?:self|justify-self|place-self|order|col|row|basis)-\\S+',
  '(?:grow|shrink)(?:-\\S+)?',
  'flex-(?:1|auto|none|initial)',
  '(?:inset(?:-[xy])?|top|right|bottom|left|start|end)-\\S+',
  '(?:absolute|relative|sticky|fixed|static)',
  '(?:min-|max-)?w-\\S+',
].join('|');
const variants = '(?:[\\w-]+(?:\\[[^\\]]*\\])?(?:/[\\w-]+)?:)*';

/** The files and globs Tailwind reads. A file is converted once `app.css` lists it. */
export function convertedFiles(css) {
  return [...css.matchAll(/^@source '([^']+)';$/gm)].map(([, path]) =>
    posix.join(posix.dirname(entry), path),
  );
}

export function tailwindConfig() {
  const css = readFileSync(fileURLToPath(new URL(`../../${entry}`, import.meta.url)), 'utf8');
  return {
    files: convertedFiles(css),
    ignores: ['**/*.test.*'],
    plugins: {
      tailwind,
      // A second instance, because one rule cannot hold two sets of options.
      'tailwind-placement': tailwind,
      'class-names': { rules: { source: classNameSource } },
    },
    settings: {
      'better-tailwindcss': {
        entryPoint: entry,
        cwd: fileURLToPath(new URL('../../', import.meta.url)),
        // The plugin compares a pattern with the whole name.
        selectors: [
          {
            kind: 'attribute',
            name: 'className|placement|.*(?:ClassName|Placement)',
            match: strings,
          },
          { kind: 'variable', name: '.*[cC]lass(?:es)?', match: strings },
        ],
      },
    },
    rules: {
      'class-names/source': 'error',
      'tailwind/no-unknown-classes': ['error', { ignore: legacyHooks }],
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
          selectors: [
            { kind: 'attribute', name: 'placement|.*Placement', match: strings },
            { kind: 'variable', name: '.*[pP]lacementClass(?:es)?', match: strings },
          ],
          restrict: [
            {
              pattern: `^(?!${variants}-?(?:${layout})$)`,
              message:
                'A caller may only place a shared control: margin, grid, flex, inset or width.',
            },
          ],
        },
      ],
    },
  };
}
