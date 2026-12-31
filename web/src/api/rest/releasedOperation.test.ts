import { expect, it } from 'vitest';
import type * as Wire from '@cma/client';
import { sandboxCurrentOperationResult } from '../../vocabulary/parkedRuntimeUpdate';
import { sandboxLifecycle } from './hierarchy';

const eligibility = { allowed: false, reason: 'not_active' } as const;

it.each([
  ['pause', 'capture_and_publish_checkpoint', 'pause_sandbox'],
  ['revive', 'home_restore', 'revive_sandbox'],
  ['image_rotation', 'teardown_runtime', 'update_sandbox_image'],
] as const)('keeps a released %s operation busy without an identity', (purpose, phase, opKind) => {
  const lifecycle = sandboxLifecycle({
    pause: eligibility,
    revive: { allowed: false, reason: 'not_paused' },
    operation: { purpose, phase, started_at: '2026-09-05T00:00:00Z' } as NonNullable<
      Wire.SandboxLifecycle['operation']
    >,
    result: {
      state: 'in_progress',
      operation_id: '',
      continuing: true,
      actions: ['observe', 'retire'],
    },
  });
  expect(lifecycle?.operation).toEqual({ opId: '', opKind, phase: 'executing' });
  // Without an identity the released operation never authorizes a result's actions.
  expect(sandboxCurrentOperationResult(lifecycle)).toBeUndefined();
});

it('maps a numbered operation unchanged', () => {
  const lifecycle = sandboxLifecycle({
    pause: eligibility,
    revive: { allowed: false, reason: 'not_paused' },
    operation: { op_id: 'pause-operation', op_kind: 'pause_sandbox', phase: 'fencing_rollback' },
  });
  expect(lifecycle?.operation).toEqual({
    opId: 'pause-operation',
    opKind: 'pause_sandbox',
    phase: 'fencing_rollback',
  });
});
