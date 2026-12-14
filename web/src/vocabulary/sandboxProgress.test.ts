import { expect, it } from 'vitest';
import { parkedRuntimeResultFixture, sandboxFixture } from '../test/hierarchy';
import { environmentActivityLabel } from './sandboxProgress';
import { environmentStatusWord } from './status';
import { sandboxStatusPresentation } from '../sandbox/presentation';

it.each([
  ['claim_prepared_sandbox', 'Starting environment'],
  ['provision_sandbox', 'Starting environment'],
  ['pause_sandbox', 'Pausing environment'],
  ['revive_sandbox', 'Resuming environment'],
  ['update_sandbox_image', 'Updating environment'],
  ['retire_sandbox', 'Deleting environment'],
] as const)('names a current %s and its rollback without printing enums', (opKind, label) => {
  const sandbox = sandboxFixture();
  const operation = { opId: 'current', opKind, phase: 'executing' as const };
  const lifecycle = { ...sandbox.lifecycle!, operation };
  expect(environmentActivityLabel({ ...sandbox, lifecycle })).toBe(label);
  expect(
    environmentActivityLabel({
      ...sandbox,
      lifecycle: { ...lifecycle, operation: { ...operation, phase: 'fencing_rollback' } },
    }),
  ).toBe('Recovering environment');
  expect(environmentActivityLabel({ ...sandbox, status: 'failed', lifecycle })).toBe(
    'Needs attention',
  );
  expect(environmentActivityLabel({ ...sandbox, status: 'retired', lifecycle })).toBe('Deleted');
});

it.each([
  ['provisioning', 'Starting'],
  ['active', 'Running'],
  ['pausing', 'Pausing'],
  ['paused', 'Paused'],
  ['reviving', 'Resuming'],
  ['rotating', 'Updating environment'],
  ['failed', 'Needs attention'],
  ['retiring', 'Deleting'],
  ['retired', 'Deleted'],
  ['unknown', 'Status unavailable'],
  ['__proto__', 'Status unavailable'],
])('labels %s from the environment vocabulary', (status, label) => {
  expect(environmentStatusWord(status)).toBe(label);
});

it.each(['active', 'paused'] as const)(
  'shows attention for a settled parked %s environment',
  (status) => {
    expect(environmentActivityLabel(parkedRuntimeResultFixture(status))).toBe(
      'Update needs attention',
    );
  },
);

it.each(['active', 'provisioning', 'rotating'] as const)(
  'uses the same %s label on Environment rows and pages',
  (status) => {
    const sandbox = sandboxFixture(status);
    expect(sandboxStatusPresentation(sandbox).label).toBe(environmentActivityLabel(sandbox));
  },
);
