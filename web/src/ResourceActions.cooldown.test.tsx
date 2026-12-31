import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { useResourceActions } from './ResourceActions';
import { AGENT_DETAIL, agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';

vi.mock('./data/resourceQuery', async (importOriginal) => {
  const original = await importOriginal<typeof import('./data/resourceQuery')>();
  return {
    ...original,
    useResourceAuthority: () => ({ ...original.useResourceAuthority(), subject: 'owner' }),
  };
});

const other = 'agt_other';
const refused = 'Too many requests. Try again.';
beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  localStorage.clear();
  sessionStorage.clear();
});
const tick = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
const press = async (name: string) => {
  fireEvent.click(screen.getByRole('button', { name }));
  await tick();
};
const dialog = () => within(screen.getByRole('dialog'));
const secondsLeft = () =>
  Number(/\d+/.exec(dialog().getByText(/^Too many requests\. Retry in \d+s\.$/).textContent!)![0]);
const close = async () => {
  fireEvent.click(dialog().getByText(/^(Close|Cancel)$/, { selector: 'button' }));
  await tick(1000);
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
};

function fixture(status: 'working' | 'stopped', retryAfterMs?: number) {
  const refusal = new ApiError(429, 'Rate limited', 'rate_limited', undefined, retryAfterMs);
  const stop = vi.fn().mockRejectedValue(refusal);
  const remove = vi.fn().mockRejectedValue(refusal);
  const client = agentClient({
    readAgent: async (id) => ({
      ...AGENT_DETAIL,
      id,
      status,
      worktree: { ...AGENT_DETAIL.worktree, agentId: id },
    }),
    readSandbox: async () => ({ ...sandboxFixture(), owner: 'owner' }),
    stopAgent: stop,
    deleteAgent: remove,
  });
  function Actions() {
    const actions = useResourceActions(client, vi.fn(), undefined, 'owner', undefined, true, {
      stopAgent: true,
      deleteAgent: true,
    });
    return (
      <>
        {[AGENT_DETAIL.id, other].flatMap((agentId) =>
          (['stop_agent', 'delete_agent'] as const).map((kind) => (
            <button key={agentId + kind} onClick={() => actions.select({ kind, agentId })}>
              {`${kind} ${agentId}`}
            </button>
          )),
        )}
        {actions.overlay}
      </>
    );
  }
  render(<Actions />);
  return { stop, remove, refusal };
}

const dialogs = {
  Stop: {
    kind: 'stop_agent',
    command: 'stop',
    status: 'working',
    submit: () => press('Stop Agent'),
    retry: /^(Stop Agent|Retry stop request)$/,
  },
  Delete: {
    kind: 'delete_agent',
    command: 'remove',
    status: 'stopped',
    submit: async () => {
      fireEvent.click(screen.getByRole('checkbox'));
      await press('Delete Agent');
    },
    retry: /^Retry delete$/,
  },
} as const;

describe.each(['Stop', 'Delete'] as const)('a rate-limited %s', (name) => {
  const { kind, command, status, submit, retry } = dialogs[name];
  const button = () => dialog().getByRole('button', { name: retry });
  const start = async (retryAfterMs?: number) => {
    const view = fixture(status, retryAfterMs);
    await press(`${kind} ${AGENT_DETAIL.id}`);
    await submit();
    return { write: view[command], refusal: view.refusal };
  };

  it('holds its button exactly as long as the server and the text say', async () => {
    const { write } = await start(35_000);
    for (let left = 35; left > 0; left -= 1) {
      expect(secondsLeft()).toBe(left);
      expect(button()).toBeDisabled();
      fireEvent.click(button());
      await tick(1000);
    }
    expect(write).toHaveBeenCalledOnce();
    expect(dialog().getByText(refused)).toBeVisible();
    expect(button()).toBeEnabled();
  });

  it('keeps the rest of a stated wait when it is reopened', async () => {
    await start(35_000);
    await tick(9000);
    await close();
    await press(`${kind} ${AGENT_DETAIL.id}`);
    expect(secondsLeft()).toBe(25);
    expect(button()).toBeDisabled();
    await tick(25_000 - 1);
    expect(button()).toBeDisabled();
    await tick(1);
    expect(button()).toBeEnabled();
  });

  it('names no time and holds nothing back when the server states no wait', async () => {
    const { write, refusal } = await start();
    const first = screen.getByRole('alert');
    expect(first.textContent).toBe(refused);
    expect(button()).toBeEnabled();

    let refuse!: (error: Error) => void;
    write.mockImplementationOnce(() => new Promise((_, reject) => (refuse = reject)));
    fireEvent.click(button());
    await tick();
    expect(write).toHaveBeenCalledTimes(2);
    expect(write.mock.calls[1]).toEqual(write.mock.calls[0]);
    // The same words are announced again only if the alert is a new one.
    expect(first).not.toBeInTheDocument();
    await act(async () => refuse(refusal));
    expect(screen.getByRole('alert').textContent).toBe(refused);
    expect(button()).toBeEnabled();

    await close();
    await press(`${kind} ${AGENT_DETAIL.id}`);
    expect(button()).toBeEnabled();
  });
});

it('does not hold back Stop for another Agent', async () => {
  const { stop } = fixture('working', 35_000);
  await press(`stop_agent ${AGENT_DETAIL.id}`);
  await press('Stop Agent');
  await close();
  await press(`stop_agent ${other}`);
  await press('Stop Agent');
  expect(stop).toHaveBeenCalledTimes(2);
  expect(stop.mock.calls[1]![0]).toBe(other);
  await close();
  await press(`stop_agent ${AGENT_DETAIL.id}`);
  expect(dialog().getByRole('button', { name: 'Stop Agent' })).toBeDisabled();
});

it.each([35_000, undefined])(
  'returns to the unresolved Delete before another Agent can be deleted (Retry-After %s)',
  async (retryAfterMs) => {
    const { remove } = fixture('stopped', retryAfterMs);
    await press(`delete_agent ${AGENT_DETAIL.id}`);
    await dialogs.Delete.submit();
    await close();
    await press(`delete_agent ${other}`);
    const retry = dialog().getByRole('button', { name: 'Retry delete' });
    expect(retry.hasAttribute('disabled')).toBe(retryAfterMs !== undefined);
    expect(remove).toHaveBeenCalledExactlyOnceWith(AGENT_DETAIL.id, expect.anything());
  },
);
