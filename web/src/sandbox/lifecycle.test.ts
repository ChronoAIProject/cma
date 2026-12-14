import { describe, expect, it } from 'vitest';
import { sandboxFixture } from '../test/hierarchy';
import {
  sandboxChildStatus,
  sandboxChildrenReadable,
  sandboxLifecycleAction,
  sandboxLifecycleLabel,
  sandboxRefreshDelay,
  sandboxUnavailableNotice,
} from './lifecycle';

describe('public Sandbox lifecycle presentation', () => {
  it('keeps history readable and labels runtime rotation without pretending it is a resume', () => {
    const sandbox = sandboxFixture('rotating');
    expect(sandboxChildrenReadable(sandbox)).toBe(true);
    expect(sandboxLifecycleLabel(sandbox)).toBe('Updating environment');
    expect(sandboxUnavailableNotice(sandbox)).toContain('history remain available');
    expect(sandboxRefreshDelay(sandbox)).toBe(1500);
  });
  it('keeps existing Agents readable and working on an Active Sandbox', () => {
    const sandbox = sandboxFixture();
    expect(sandboxChildrenReadable(sandbox)).toBe(true);
    expect(sandboxChildStatus(sandbox, 'working')).toBe('working');
    expect(sandboxLifecycleLabel(sandbox)).toBe('Running');
    expect(sandboxUnavailableNotice(sandbox)).toBeUndefined();
  });
  it.each(['active', 'paused'] as const)(
    'does not infer %s eligibility when unreported',
    (status) => {
      expect(
        sandboxLifecycleAction({ ...sandboxFixture(status), lifecycle: undefined }),
      ).toMatchObject({
        allowed: false,
        reason: 'Action availability is not reported.',
      });
    },
  );

  it.each(['active', 'paused'] as const)('holds stale %s eligibility', (status) => {
    expect(sandboxLifecycleAction(sandboxFixture(status), true)).toMatchObject({
      allowed: false,
      reason: 'Status is unavailable. Reconnecting.',
    });
  });

  it('keeps Live while work blocks Pause and keeps the fast cadence', () => {
    const sandbox = sandboxFixture();
    const saving = {
      ...sandbox,
      lifecycle: {
        pause: { allowed: false, reason: 'work_in_progress' as const },
        revive: { allowed: false, reason: 'not_paused' as const },
      },
    };
    expect(sandboxLifecycleLabel(saving)).toBe('Running');
    expect(sandboxRefreshDelay(saving)).toBe(1500);
    expect(sandboxLifecycleAction(saving)).toMatchObject({
      kind: 'pause_sandbox',
      allowed: false,
    });
  });

  it('uses eligibility while preserving the separate Resume command', () => {
    expect(sandboxLifecycleAction(sandboxFixture('paused'))).toMatchObject({
      kind: 'revive_sandbox',
      label: 'Resume',
      allowed: true,
    });
    expect(sandboxLifecycleAction(sandboxFixture())).toMatchObject({
      kind: 'pause_sandbox',
      label: 'Pause',
      allowed: true,
    });
    expect(sandboxRefreshDelay(sandboxFixture())).toBe(5000);
  });

  it('reports a recorded lifecycle operation independently of the status word', () => {
    const sandbox = sandboxFixture('paused');
    const resuming = {
      ...sandbox,
      lifecycle: {
        pause: { allowed: false, reason: 'not_active' as const },
        revive: { allowed: false, reason: 'work_in_progress' as const },
        operation: {
          opKind: 'revive_sandbox' as const,
          phase: 'executing' as const,
          opId: 'revive-operation',
        },
      },
    };
    expect(sandboxLifecycleLabel(resuming)).toBe('Resuming');
    expect(sandboxLifecycleAction(resuming)).toMatchObject({
      allowed: false,
      reason: expect.stringContaining('work is in progress'),
    });
    expect(sandboxRefreshDelay(resuming)).toBe(1500);
  });

  it('keeps Pausing while rollback is fenced', () => {
    const sandbox = sandboxFixture('pausing');
    expect(
      sandboxLifecycleLabel({
        ...sandbox,
        lifecycle: {
          ...sandbox.lifecycle!,
          operation: {
            opKind: 'pause_sandbox',
            phase: 'fencing_rollback',
            opId: 'pause-operation',
          },
        },
      }),
    ).toBe('Pausing');
  });
});
