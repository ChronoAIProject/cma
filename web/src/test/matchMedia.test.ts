import { expect, it, vi } from 'vitest';

it('answers matchMedia without a mock, which Vitest would keep until the file ends', () => {
  const functions = Object.entries(window.matchMedia('(min-width: 1024px)')).filter(
    ([, value]) => typeof value === 'function',
  );

  expect(functions.map(([name]) => name)).toEqual([
    'addEventListener',
    'removeEventListener',
    'addListener',
    'removeListener',
    'dispatchEvent',
  ]);
  expect(functions.filter(([, value]) => vi.isMockFunction(value))).toEqual([]);
});
