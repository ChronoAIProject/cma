import { expect, it } from 'vitest';
import { statusLabel } from './status';

it.each([
  ['active', 'Live'],
  ['provisioning', 'Provisioning'],

  ['reviving', 'Resuming'],
  ['rotating', 'Updating runtime'],

  ['pausing', 'Pausing'],
  ['paused', 'Paused'],
  ['retiring', 'Deleting'],
  ['retired', 'Deleted'],
  ['ready', 'Ready'],
  ['preparing', 'Starting'],
  ['creating', 'Starting'],
  ['starting', 'Starting'],
  ['working', 'Working'],
  ['stopping', 'Stopping'],
  ['stopped', 'Stopped'],
  ['restarting', 'Restarting'],
  ['deleting', 'Deleting'],
  ['failed', 'Needs attention'],
] as const)('names resource state %s as %s, never Done', (status, label) => {
  expect(statusLabel(status)).toBe(label);
});
