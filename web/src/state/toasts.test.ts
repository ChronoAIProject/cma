import { afterEach, expect, it, vi } from 'vitest';
import {
  invalidateToasts,
  setToastScope,
  publishToast,
  dismissToast,
  runToastAction,
} from './toasts';
const scope = {
  viewerId: 'owner',
  authEpoch: 7,
  resource: 'agent-manager:sandbox:sample',
  stateRevision: 'pending',
};
const input = { id: 'op', scope, tone: 'info' as const, message: 'Request accepted.' };
afterEach(() => invalidateToasts({}));

it('rejects unregistered and superseded asynchronous publishers', () => {
  expect(publishToast(input)).toBe(false);
  setToastScope(scope);
  expect(publishToast(input)).toBe(true);
  setToastScope({ ...scope, stateRevision: 'terminal' });
  expect(publishToast(input)).toBe(false);
  expect(
    publishToast({ ...input, scope: { ...scope, stateRevision: 'terminal' }, tone: 'success' }),
  ).toBe(true);
  invalidateToasts({ viewerId: 'owner', authEpoch: 7 });
  expect(publishToast({ ...input, scope: { ...scope, stateRevision: 'terminal' } })).toBe(false);
});
it('withdraws stale action callbacks when an entry is invalidated', () => {
  const run = vi.fn();
  setToastScope(scope);
  publishToast({ ...input, action: { label: 'View status', run } });
  invalidateToasts({ resource: scope.resource });
  runToastAction(input.id, 1);
  dismissToast(input.id, 1);
  expect(run).not.toHaveBeenCalled();
});
