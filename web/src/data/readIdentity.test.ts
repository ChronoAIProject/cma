import { expect, it } from 'vitest';
import { scheduledReadKey } from './readIdentity';
it('preserves viewer, epoch, service, resource, operation and parameter distinctions', () => {
  const base = ['owner', 1, 'manager', 'sandbox', 'fixture', 'detail', false] as const;
  expect(scheduledReadKey(base)).toEqual([
    'owner',
    1,
    'scheduled-read',
    'manager',
    'sandbox',
    'fixture',
    'detail',
    false,
  ]);
  const variants = [
    ['other', 1, 'manager', 'sandbox', 'fixture', 'detail', false],
    ['owner', 2, 'manager', 'sandbox', 'fixture', 'detail', false],
    ['owner', 1, 'gateway', 'sandbox', 'fixture', 'detail', false],
    ['owner', 1, 'manager', 'workspace', 'fixture', 'detail', false],
    ['owner', 1, 'manager', 'sandbox', 'other', 'detail', false],
    ['owner', 1, 'manager', 'sandbox', 'fixture', 'list', false],
    ['owner', 1, 'manager', 'sandbox', 'fixture', 'detail', true],
  ] as const;
  for (const identity of variants)
    expect(scheduledReadKey(identity)).not.toEqual(scheduledReadKey(base));
});
