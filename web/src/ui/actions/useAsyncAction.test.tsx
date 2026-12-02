import { StrictMode } from 'react';
import { act, render, renderHook, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ActionButton } from './ActionButton';
import { useAsyncAction } from './useAsyncAction';
import type { ActionOutcome, AsyncActionOptions } from './types';

const succeeded: ActionOutcome = { kind: 'succeeded', message: 'Saved.' };
const rejected: ActionOutcome = { kind: 'rejected', message: 'Review the form.' };
const unknown: ActionOutcome = { kind: 'unknown', message: 'Check the saved request.' };

function deferred() {
  let resolve!: (outcome: ActionOutcome) => void;
  const result = new Promise<ActionOutcome>((done) => {
    resolve = done;
  });
  return { result, resolve };
}

function options(overrides: Partial<AsyncActionOptions> = {}): AsyncActionOptions {
  return {
    execute: vi.fn().mockResolvedValue(succeeded),
    availability: { allowed: true },
    pendingLabel: 'Saving…',
    unknownMessage: unknown.message,
    reportUnexpectedError: vi.fn(),
    ...overrides,
  };
}

it('shares the pre-render latch across buttons and form submission', async () => {
  const pending = deferred();
  const execute = vi.fn(() => pending.result);
  const configuration = options({ execute });

  function Form() {
    const action = useAsyncAction(configuration);
    const statusProps: { readonly eventKey: string } = { eventKey: action.eventKey };
    return (
      <form
        aria-label="Settings"
        onSubmit={(event) => {
          event.preventDefault();
          void action.run();
        }}
      >
        <ActionButton action={action}>Save</ActionButton>
        <ActionButton action={action}>Save settings</ActionButton>
        <output data-event-key={statusProps.eventKey}>{action.state.phase}</output>
      </form>
    );
  }

  render(
    <StrictMode>
      <Form />
    </StrictMode>,
  );
  const form = screen.getByRole('form', { name: 'Settings' });
  const save = screen.getByRole('button', { name: 'Save' });
  const other = screen.getByRole('button', { name: 'Save settings' });
  const status = screen.getByRole('status');
  const idleKey = status.dataset.eventKey;
  expect(idleKey).toBeTruthy();
  save.focus();
  act(() => {
    save.click();
    save.click();
    other.click();
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
  });
  expect(execute).toHaveBeenCalledTimes(1);
  const pendingKey = status.dataset.eventKey;
  expect(pendingKey).not.toBe(idleKey);
  act(() => other.click());
  expect(status.dataset.eventKey).toBe(pendingKey);
  expect(save).toHaveFocus();
  expect(save).toHaveAccessibleName('Save');
  expect(save).toHaveAccessibleDescription('Saving…');
  expect(save).toHaveAttribute('type', 'button');
  expect(save).toHaveAttribute('aria-disabled', 'true');
  expect(save).toHaveAttribute('aria-busy', 'true');
  expect(save).not.toHaveAttribute('disabled');
  expect(other).toHaveAttribute('aria-busy', 'true');

  await act(async () => pending.resolve(succeeded));
  expect(status).toHaveTextContent('settled');
  expect(status.dataset.eventKey).toBe(pendingKey);
  expect(save).toHaveFocus();
  expect(save).not.toHaveAttribute('aria-busy');
  expect(save).not.toHaveAttribute('aria-disabled');
});

it('allows a new explicit attempt after a known rejection only while permitted', async () => {
  const execute = vi.fn().mockResolvedValueOnce(rejected).mockResolvedValueOnce(succeeded);
  const configuration = options({ execute });
  const { result, rerender } = renderHook(useAsyncAction, { initialProps: configuration });

  await act(() => result.current.run());
  expect(result.current.state).toEqual({ phase: 'settled', outcome: rejected });
  const rejectedKey = result.current.eventKey;
  expect(result.current.canRun).toBe(true);
  const run = result.current.run;

  rerender({ ...configuration, availability: { allowed: false, reasonId: 'read-only' } });
  expect(result.current.canRun).toBe(false);
  await act(run);
  expect(execute).toHaveBeenCalledTimes(1);
  expect(result.current.eventKey).toBe(rejectedKey);

  rerender(configuration);
  await act(run);
  expect(result.current.state).toEqual({ phase: 'settled', outcome: succeeded });
  expect(result.current.eventKey).not.toBe(rejectedKey);
  expect(execute).toHaveBeenCalledTimes(2);
});

it('keeps an unknown request locked until the adapter establishes its outcome', async () => {
  const requestIdentity = { key: 'fixture-operation', revision: 7 };
  const submit = vi.fn().mockResolvedValue(unknown);
  const lookup = vi.fn().mockResolvedValueOnce(unknown).mockResolvedValueOnce(succeeded);
  const configuration = options({
    execute: () => submit(requestIdentity),
    reconcile: () => lookup(requestIdentity),
  });
  const { result, rerender } = renderHook(useAsyncAction, { initialProps: configuration });
  const idleKey = result.current.eventKey;
  await act(() => result.current.reconcile());
  expect(lookup).not.toHaveBeenCalled();
  expect(result.current.eventKey).toBe(idleKey);
  await act(() => result.current.run());
  const unknownKey = result.current.eventKey;
  await act(() => result.current.run());
  expect(submit).toHaveBeenCalledExactlyOnceWith(requestIdentity);
  expect(result.current.eventKey).toBe(unknownKey);

  rerender({ ...configuration, availability: { allowed: false, reasonId: 'read-only' } });
  expect(result.current.canRun).toBe(false);
  expect(result.current.canReconcile).toBe(true);
  await act(async () => {
    await Promise.all([result.current.reconcile(), result.current.reconcile()]);
  });
  expect(lookup).toHaveBeenCalledExactlyOnceWith(requestIdentity);
  expect(result.current.state).toEqual({ phase: 'settled', outcome: unknown });
  const reconciliationKey = result.current.eventKey;
  expect(reconciliationKey).not.toBe(unknownKey);
  expect(result.current.canRun).toBe(false);

  await act(() => result.current.reconcile());
  expect(result.current.state).toEqual({ phase: 'settled', outcome: succeeded });
  expect(result.current.eventKey).not.toBe(reconciliationKey);
  expect(lookup.mock.calls).toEqual([[requestIdentity], [requestIdentity]]);
  expect(result.current.canReconcile).toBe(false);
});

it('identifies consecutive actions with the same immediately settled outcome', async () => {
  const { result } = renderHook(useAsyncAction, { initialProps: options() });
  await act(() => result.current.run());
  const firstKey = result.current.eventKey;
  await act(() => result.current.run());
  expect(result.current.state).toEqual({ phase: 'settled', outcome: succeeded });
  expect(result.current.eventKey).not.toBe(firstKey);
});

it('projects an unexpected failure to safe copy and reports the original error', async () => {
  const failure = new Error('Private diagnostic detail');
  const configuration = options({ execute: vi.fn().mockRejectedValue(failure) });
  const { result } = renderHook(useAsyncAction, { initialProps: configuration });
  await act(() => result.current.run());
  await act(() => result.current.run());
  await act(() => result.current.reconcile());
  expect(configuration.execute).toHaveBeenCalledTimes(1);
  expect(configuration.reportUnexpectedError).toHaveBeenCalledExactlyOnceWith(failure);
  expect(result.current.state).toEqual({ phase: 'settled', outcome: unknown });
  expect(result.current.canRun).toBe(false);
  expect(result.current.canReconcile).toBe(false);
});

it('prevents stale entry points after unmount and lets the accepted operation settle', async () => {
  const pending = deferred();
  const execute = vi.fn(() => pending.result);
  const { result, unmount } = renderHook(useAsyncAction, {
    initialProps: options({ execute }),
  });
  const run = result.current.run;
  act(() => void run());
  expect(result.current.busy).toBe(true);
  unmount();
  await act(async () => {
    pending.resolve(succeeded);
    await run();
  });
  expect(execute).toHaveBeenCalledTimes(1);
  expect(result.current.state).toEqual({ phase: 'pending', operation: 'execute' });
});

it('associates the unavailable reason and keeps reconciliation independently operable', async () => {
  const reconcile = vi.fn().mockResolvedValue(succeeded);
  const execute = vi.fn().mockResolvedValue(unknown);

  function Actions({ allowed }: { readonly allowed: boolean }) {
    const action = useAsyncAction(
      options({
        execute,
        reconcile,
        availability: allowed ? { allowed: true } : { allowed: false, reasonId: 'read-only' },
      }),
    );
    return (
      <>
        <ActionButton action={action} aria-describedby="save-details">
          Save
        </ActionButton>
        <ActionButton action={action} operation="reconcile">
          Check request
        </ActionButton>
        <p id="save-details">Save settings.</p>
        <p id="read-only">Read-only access.</p>
      </>
    );
  }

  const { rerender } = render(<Actions allowed />);
  const save = screen.getByRole('button', { name: 'Save' });
  await act(async () => save.click());
  rerender(<Actions allowed={false} />);
  expect(save).toHaveAccessibleDescription('Save settings. Read-only access.');
  const check = screen.getByRole('button', { name: 'Check request' });
  expect(check).not.toHaveAttribute('aria-disabled');
  await act(async () => check.click());
  expect(reconcile).toHaveBeenCalledTimes(1);
  expect(check).toHaveAttribute('aria-disabled', 'true');
  expect(save).toHaveAttribute('aria-disabled', 'true');
});
