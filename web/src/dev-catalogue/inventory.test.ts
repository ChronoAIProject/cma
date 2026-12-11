import { expect, it } from 'vitest';
import { controlExamples } from './controls';
import { collectionExamples } from './collections';
import { feedbackExamples } from './feedback';
import { overlayExamples } from './overlays';
import { foundationExamples } from './foundation';
import * as icons from '../ui/icons';
import * as glyphs from '../ui/glyphs';
import type { Example } from './example';

const discovered = import.meta.glob<{ group: string; examples: readonly Example[] }>(
  './*/examples.tsx',
  { eager: true },
);

const uiModules = import.meta.glob<Record<string, unknown>>(
  ['../ui/**/*.tsx', '!../ui/**/*.test.tsx', '!../ui/**/*.fixture.tsx'],
  { eager: true },
);

it('lists every shared UI component and glyph', () => {
  const components = Object.values(uiModules).flatMap((module) =>
    Object.entries(module)
      .filter(([name, value]) => /^[A-Z][a-z]/.test(name) && typeof value === 'function')
      .map(([name]) => name),
  );
  const listed = [
    ...[
      ...controlExamples,
      ...collectionExamples,
      ...feedbackExamples,
      ...overlayExamples,
      ...foundationExamples,
      ...Object.values(discovered).flatMap(({ examples }) => examples),
    ].flatMap(({ name, alsoCovers = [] }) => [name, ...alsoCovers]),
    ...Object.keys({ ...icons, ...glyphs }),
  ];
  expect(listed.sort()).toEqual(components.sort());
});
