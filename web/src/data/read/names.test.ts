import { expect, it } from 'vitest';

const modules = import.meta.glob<Readonly<Record<string, unknown>>>(
  ['../**/*.ts', '!../**/*.test.ts', '!../**/*.test-support.ts'],
  { eager: true },
);

const isRead = (value: unknown): value is { readonly name: string } =>
  typeof value === 'object' && value !== null && 'name' in value && 'read' in value;

it('gives every read a name of its own, so that one read shows each kind of resource', () => {
  const reads = new Set(Object.values(modules).flatMap((module) => Object.values(module)));
  const names = [...reads].filter(isRead).map(({ name }) => name);
  expect(names).toContain('bot.detail');
  expect(names.filter((name, index) => names.indexOf(name) !== index)).toEqual([]);
});
