import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ToastRegion } from './ToastRegion';
import { invalidateToasts, publishToast, setToastScope, type ToastInput } from '../state/toasts';
const scope = {
  viewerId: 'owner',
  authEpoch: 1,
  resource: 'agent-manager:sandbox:fixture',
  stateRevision: 'paused',
};
const input: ToastInput = { id: 'pause', scope, tone: 'success', message: 'Sandbox paused.' };
const list = () => screen.queryByRole('list', { name: 'Current notifications' });
const tick = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
beforeEach(() => {
  vi.useFakeTimers();
  setToastScope(scope);
});
afterEach(() => {
  invalidateToasts({});
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it.each([false, true])('dismisses every success at exactly 4 s (action: %s)', async (action) => {
  render(<ToastRegion />);
  act(() => {
    publishToast({
      ...input,
      action: action ? { label: 'View progress', run: vi.fn() } : undefined,
    });
  });
  expect(list()).toBeVisible();
  await tick(3999);
  expect(list()).toBeVisible();
  await tick(1);
  expect(list()).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toBeEmptyDOMElement();
});

it.each(['hover', 'focus', 'hidden'] as const)(
  'pauses the visible lifetime while %s',
  async (reason) => {
    render(<ToastRegion />);
    act(() => {
      publishToast(input);
    });
    await tick(1000);
    const item = within(list()!).getByRole('listitem');
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
    const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
    if (reason === 'hover') fireEvent.pointerEnter(item);
    if (reason === 'focus') act(() => within(item).getByRole('button').focus());
    if (reason === 'hidden') {
      hidden.mockReturnValue(true);
      visibility.mockReturnValue('hidden');
      fireEvent(document, new Event('visibilitychange', { bubbles: true }));
    }
    await tick(10_000);
    expect(list()).toBeVisible();
    if (reason === 'hover') fireEvent.pointerLeave(item);
    if (reason === 'focus') act(() => within(item).getByRole('button').blur());
    if (reason === 'hidden') {
      hidden.mockReturnValue(false);
      visibility.mockReturnValue('visible');
      fireEvent(document, new Event('visibilitychange', { bubbles: true }));
    }
    await tick(2999);
    expect(list()).toBeVisible();
    await tick(1);
    expect(list()).not.toBeInTheDocument();
  },
);

it.each(['dismiss', 'invalidate'] as const)(
  'removes a paused toast by %s and recovers focus',
  async (mode) => {
    render(
      <>
        <main tabIndex={-1}>
          <h1>Sandbox</h1>
          <button>Pause</button>
        </main>
        <ToastRegion />
      </>,
    );
    const trigger = screen.getByRole('button', { name: 'Pause' });
    act(() => {
      trigger.focus();
      publishToast(input);
    });
    expect(trigger).toHaveFocus();
    const dismiss = screen.getByRole('button', { name: 'Dismiss notification' });
    act(() => dismiss.focus());
    if (mode === 'dismiss') fireEvent.click(dismiss);
    else act(() => invalidateToasts({ resource: scope.resource }));
    await tick(0);
    expect(list()).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  },
);

it('restores focus to main when a connected trigger can no longer take focus', async () => {
  render(
    <>
      <main tabIndex={-1}>
        <h1 tabIndex={-1}>Sandbox</h1>
      </main>
      <ToastRegion />
    </>,
  );
  const trigger = screen.getByRole('heading');
  act(() => {
    trigger.focus();
    publishToast(input);
  });
  const dismiss = screen.getByRole('button', { name: 'Dismiss notification' });
  act(() => dismiss.focus());
  trigger.removeAttribute('tabindex');
  fireEvent.click(dismiss);
  await tick(0);
  expect(screen.getByRole('main')).toHaveFocus();
});

it('uses one region, updates an operation in place and announces only changed messages', async () => {
  render(<ToastRegion />);
  act(() => {
    publishToast({ ...input, tone: 'info', message: 'Pause accepted.' });
  });
  const item = within(list()!).getByRole('listitem');
  expect(screen.getAllByRole('region', { name: 'Notifications' })).toHaveLength(1);
  const live = screen.getByRole('status');
  expect(live).toHaveTextContent('Pause accepted.');
  act(() => {
    publishToast({ ...input, tone: 'warning', message: 'Check progress.' });
  });
  expect(within(list()!).getByRole('listitem')).toBe(item);
  expect(live).toHaveTextContent('Check progress.');
  await tick(10000);
  expect(item).toBeVisible();
  const separate = { ...scope, resource: 'agent-manager:deletions' };
  act(() => {
    setToastScope(separate);
    publishToast({
      ...input,
      id: 'other',
      scope: separate,
      tone: 'info',
      message: 'Deleting 1 environment',
    });
  });
  expect(live).toHaveTextContent(/^Deleting 1 environment$/);
  expect(within(list()!).getAllByRole('listitem')).toHaveLength(2);
  act(() => invalidateToasts({ resource: separate.resource }));
  expect(live).toBeEmptyDOMElement();
  expect(item).toBeVisible();
});

it('keeps the announcement and expiry when the same success is published again', async () => {
  render(<ToastRegion />);
  act(() => {
    publishToast(input);
  });
  const live = screen.getByRole('status');
  const announcement = live.firstElementChild;
  expect(announcement).toHaveTextContent(input.message);
  await tick(2500);

  act(() => {
    publishToast(input);
  });
  expect.soft(live.firstElementChild).toBe(announcement);
  await tick(1499);
  expect(list()).toBeVisible();
  await tick(1);
  expect(list()).not.toBeInTheDocument();
});

it('preserves focus moved to another control before toast cleanup completes', async () => {
  render(
    <>
      <main tabIndex={-1}>
        <button>Pause</button>
        <button>Other control</button>
      </main>
      <ToastRegion />
    </>,
  );
  const trigger = screen.getByRole('button', { name: 'Pause' });
  const other = screen.getByRole('button', { name: 'Other control' });
  act(() => {
    trigger.focus();
    publishToast(input);
  });
  const dismiss = screen.getByRole('button', { name: 'Dismiss notification' });
  act(() => dismiss.focus());
  expect(dismiss).toHaveFocus();

  act(() => invalidateToasts({ resource: scope.resource }));
  act(() => other.focus());
  await tick(0);

  expect(list()).not.toBeInTheDocument();
  expect(other).toHaveFocus();
});
