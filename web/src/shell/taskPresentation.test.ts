import { expect, it } from 'vitest';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { taskPresentation } from './taskPresentation';
import { taskStatus } from './taskStatus';

const agent = { ...workspaceFixture().agents[0]!, taskStatus: 'completed' as const };

it('uses an unfinished image rotation even when the Sandbox still reports Active', () => {
  const sandbox = sandboxFixture();
  const rotating = {
    ...sandbox,
    lifecycle: {
      ...sandbox.lifecycle!,
      operation: {
        opId: 'update-operation',
        opKind: 'update_sandbox_image' as const,
        phase: 'executing' as const,
      },
    },
  };
  expect(taskPresentation(agent, rotating, 'fresh')).toMatchObject({
    group: 'Updating environment',
    label: 'Turn ended',
    parentNotice: 'Updating environment',
    showRunningTime: false,
  });
  expect(taskStatus(agent, rotating)).toBe('starting');
  expect(taskStatus(agent)).toBe('completed');
});

it('respects a reported pause or revival instead of interpreting it as image rotation', () => {
  const sandbox = sandboxFixture('rotating');
  for (const opKind of ['pause_sandbox', 'revive_sandbox'] as const) {
    const presentation = taskPresentation(
      agent,
      {
        ...sandbox,
        lifecycle: {
          ...sandbox.lifecycle!,
          operation: { opId: opKind, opKind, phase: 'executing' },
        },
      },
      'fresh',
    );
    expect(presentation?.group).toBeUndefined();
    expect(presentation?.parentNotice).toBeUndefined();
  }
});

it.each(['retiring', 'retired'] as const)(
  'hides %s parents before using stale observations',
  (status) => {
    expect(taskPresentation(agent, sandboxFixture(status), 'stale')).toBeUndefined();
  },
);

it('leaves an unknown task outcome unknown when the environment is healthy', () => {
  expect(
    taskPresentation({ ...agent, taskStatus: undefined }, sandboxFixture(), 'fresh'),
  ).toMatchObject({
    label: 'Status unavailable',
    status: 'unknown',
    showRunningTime: false,
  });
});
