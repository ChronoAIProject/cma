import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { DeletionRequest } from './deletion';
import { useDeletionNotice } from './useDeletionNotice';
import { clearSignedOutTab, retainVerifiedTabOwner } from './auth/tabRecovery';
import { tabCleanup } from './tabCleanup';

const first: DeletionRequest = {
  key: 'first',
  accepted: true,
  action: { kind: 'delete_agent', agentId: 'a' },
};
const second: DeletionRequest = {
  key: 'second',
  accepted: false,
  action: { kind: 'delete_sandbox', sandboxId: 'b' },
};
const environment = { view: '/sandboxes/b', environment: true };
afterEach(() => vi.restoreAllMocks());

it('keeps the dismissed set hidden through updates, retries, partial settlement and remount', () => {
  const view = renderHook(({ requests }) => useDeletionNotice('owner', requests, environment), {
    initialProps: { requests: [first, second] },
  });
  act(() => view.result.current.dismiss());
  expect(view.result.current.eligible).toBe(false);
  view.rerender({
    requests: [
      { ...second, accepted: true },
      { ...first, deleteSent: true },
    ],
  });
  expect(view.result.current.eligible).toBe(false);
  view.rerender({
    requests: [
      {
        ...first,
        stop: {
          key: 'stop-key',
          phase: 'accepted',
          sandboxId: 'sandbox',
          workspaceId: 'workspace',
          worktreeId: 'worktree',
        },
      },
      second,
    ],
  });
  expect(view.result.current.eligible).toBe(false);
  view.rerender({ requests: [second] });
  expect(view.result.current.eligible).toBe(false);
  view.unmount();
  const reloaded = renderHook(({ requests }) => useDeletionNotice('owner', requests, environment), {
    initialProps: { requests: [second] },
  });
  expect(reloaded.result.current.eligible).toBe(false);
  reloaded.rerender({ requests: [first, second] });
  expect(reloaded.result.current.eligible).toBe(false);
  reloaded.rerender({ requests: [second, { ...first, key: 'new-intent' }] });
  expect(reloaded.result.current.eligible).toBe(true);
});

it('keeps aggregate eligibility independent of navigation, including delayed acceptance', () => {
  const view = renderHook(
    ({ requests, context }) => useDeletionNotice('owner', requests, context),
    { initialProps: { requests: [first], context: { view: '/agents/a', environment: false } } },
  );
  expect(view.result.current.eligible).toBe(true);
  act(() => view.result.current.openList());
  view.rerender({ requests: [first, second], context: { view: '/', environment: false } });
  expect(view.result.current.eligible).toBe(true);
  expect(view.result.current.open).toBe(false);
  act(() => view.result.current.dismiss());
  view.rerender({ requests: [first, { ...second, accepted: true }], context: environment });
  expect(view.result.current.eligible).toBe(false);
});

it('isolates users and resets the open list on owner changes', () => {
  const view = renderHook(({ viewer }) => useDeletionNotice(viewer, [first], environment), {
    initialProps: { viewer: 'first-owner' },
  });
  act(() => {
    view.result.current.dismiss();
    view.result.current.openList();
  });
  view.rerender({ viewer: 'second-owner' });
  expect(view.result.current.eligible).toBe(true);
  expect(view.result.current.open).toBe(false);
  view.rerender({ viewer: 'first-owner' });
  expect(view.result.current.eligible).toBe(false);
});

it('keeps the progress list closed after the last request settles and a new request appears', () => {
  const view = renderHook(({ requests }) => useDeletionNotice('owner', requests, environment), {
    initialProps: { requests: [first] },
  });
  act(() => view.result.current.openList());
  expect(view.result.current.open).toBe(true);
  view.rerender({ requests: [] });
  expect(view.result.current.open).toBe(false);
  view.rerender({ requests: [second] });
  expect(view.result.current.open).toBe(false);
});

it('remembers dismissal in memory when session storage is unavailable', () => {
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('Storage unavailable');
  });
  const view = renderHook(() => useDeletionNotice('blocked-storage-owner', [first], environment));
  act(() => view.result.current.dismiss());
  view.unmount();
  const reloaded = renderHook(() =>
    useDeletionNotice('blocked-storage-owner', [first], environment),
  );
  expect(reloaded.result.current.eligible).toBe(false);
});

it('treats malformed session preferences as empty without changing requests', () => {
  sessionStorage.setItem('cma:deletion-notice:v1:owner', '{broken');
  const view = renderHook(() => useDeletionNotice('owner', [first], environment));
  expect(view.result.current.eligible).toBe(true);
  act(() => view.result.current.dismiss());
  expect(view.result.current.eligible).toBe(false);
});

it('starts a new browser session without the previous dismissal', () => {
  const view = renderHook(() => useDeletionNotice('new-session-owner', [first], environment));
  act(() => view.result.current.dismiss());
  view.unmount();
  sessionStorage.clear();
  const fresh = renderHook(() => useDeletionNotice('new-session-owner', [first], environment));
  expect(fresh.result.current.eligible).toBe(true);
});

it('retires temporary dismissal recovery at the end of a verified session', () => {
  retainVerifiedTabOwner('fixture-notice-owner', tabCleanup);
  const blocked = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('Storage unavailable');
  });
  const view = renderHook(() => useDeletionNotice('fixture-notice-owner', [first], environment));
  act(() => view.result.current.dismiss());
  expect(view.result.current.eligible).toBe(false);
  view.unmount();
  blocked.mockRestore();
  clearSignedOutTab(tabCleanup);
  retainVerifiedTabOwner('fixture-notice-owner', tabCleanup);
  const next = renderHook(() => useDeletionNotice('fixture-notice-owner', [first], environment));
  expect(next.result.current.eligible).toBe(true);
  next.unmount();
  clearSignedOutTab(tabCleanup);
});
