import { deferred } from './testing/deferred.test-support';
import { fundingRefusal } from '../test/sandboxFunding';
import { ApiError, type Cma, type SandboxStanding } from '@cma/client';
import { focusManager } from '@tanstack/react-query';
import { act, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { renderHookWithQueryClient as renderHook } from '../test/query';
import { QueryIdentity } from './queryIdentity';
import { useSandboxStanding } from './sandboxStanding';

let subject = 'owner-a';
vi.mock('../auth/identity', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../auth/identity')>()),
  useAuthenticatedSubject: () => subject,
}));

const retained = ['read_history', 'download_files', 'delete_sandbox', 'top_up'] as const;
const spending = [
  'create_sandbox',
  'resume_sandbox',
  'new_conversation',
  'continue_compute',
] as const;

function decision(funding_state: 'normal' | 'restricted', revision = '42', owner = subject) {
  const standing: SandboxStanding = {
    schema_version: 1,
    owner_ref: { issuer: 'https://identity.example', subject: owner, kind: 'user' },
    account_ref: 'account-' + owner,
    service_id: 'cma-sandbox',
    standing_revision: revision,
    policy_version: 'fixture-policy',
    funding_state,
    reason_code: funding_state === 'normal' ? 'ok' : 'buffer_exceeded',
    observed_at_ms: String(Date.now()),
    valid_until_ms: String(Date.now() + 30_000),
    allowed_actions: funding_state === 'normal' ? [...spending, ...retained] : retained,
    usage_watermark: 'fixture-watermark',
    top_up_url: 'https://identity.example/top-up',
  };
  return { enabled: true as const, standing };
}

type Read = Cma['sandboxStanding']['read'];
type Reply = Awaited<ReturnType<Read>>;

beforeEach(() => {
  subject = 'owner-a';
  focusManager.setFocused(true);
});
afterEach(() => {
  focusManager.setFocused(undefined);
  vi.useRealTimers();
});

it.each(['disabled', 'missing route'] as const)(
  'stops polling after %s and resumes when a recheck discovers enabled funding',
  async (discovery) => {
    vi.useFakeTimers();
    const read = vi.fn<Read>().mockResolvedValue({ enabled: false });
    if (discovery === 'missing route') {
      read.mockRejectedValueOnce(new ApiError(404, 'Standing route unavailable'));
    }
    const source = { read };
    const hook = renderHook(() => useSandboxStanding(source, true));
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(read).toHaveBeenCalledOnce();
    expect(hook.result.current).toMatchObject({
      checking: false,
      enabled: false,
      blocked: false,
      unavailable: false,
      standing: undefined,
    });

    await act(() => vi.advanceTimersByTimeAsync(600_000));
    expect(read).toHaveBeenCalledOnce();

    act(() => focusManager.setFocused(false));
    await act(async () => focusManager.setFocused(true));
    expect(read).toHaveBeenCalledTimes(2);

    read.mockResolvedValueOnce(decision('normal'));
    await act(async () => hook.result.current.recheck());
    expect(read).toHaveBeenCalledTimes(3);

    read.mockResolvedValueOnce(decision('restricted', '43'));
    await act(() => vi.advanceTimersByTimeAsync(4999));
    expect(read).toHaveBeenCalledTimes(3);
    expect(hook.result.current.standing?.funding_state).toBe('normal');
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(read).toHaveBeenCalledTimes(4);
    expect(read.mock.calls[3]?.[0]?.minStandingRevision).toBe('42');

    await act(() => vi.advanceTimersByTimeAsync(4999));
    expect(read).toHaveBeenCalledTimes(4);
    expect(hook.result.current.standing?.funding_state).toBe('restricted');
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(read).toHaveBeenCalledTimes(5);
    expect(read.mock.calls[4]?.[0]?.minStandingRevision).toBe('43');

    await act(() => vi.advanceTimersByTimeAsync(600_000));
    expect(read).toHaveBeenCalledTimes(5);
    expect(hook.result.current.enabled).toBe(false);
    expect(hook.result.current.canSpend()).toBe(true);
  },
);

it('polls for recovery after a spending refusal and a failed recheck with cached disabled data', async () => {
  vi.useFakeTimers();
  const read = vi
    .fn<Read>()
    .mockResolvedValueOnce({ enabled: false })
    .mockRejectedValueOnce(new ApiError(503, 'Dependency unavailable'))
    .mockImplementationOnce(async () => decision('normal', '44'));
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(read).toHaveBeenCalledOnce();

  await act(async () => hook.result.current.reportRefusal(fundingRefusal()));
  expect(read).toHaveBeenCalledTimes(2);
  expect(hook.result.current.canSpend()).toBe(false);
  expect(hook.result.current.enabled).toBe(false);

  await act(() => vi.advanceTimersByTimeAsync(4999));
  expect(read).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(read).toHaveBeenCalledTimes(3);
  expect(read.mock.calls[2]?.[0]?.minStandingRevision).toBe('43');
  expect(hook.result.current.standing?.standing_revision).toBe('44');
  expect(hook.result.current.canSpend()).toBe(true);
});

it('withholds stale denials on recheck, then unlocks on fresh higher authority', async () => {
  let reply!: (value: Reply) => void;
  const read = vi
    .fn<Read>()
    .mockResolvedValueOnce(decision('restricted'))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          reply = resolve;
        }),
    );
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  await waitFor(() => expect(hook.result.current.standing?.funding_state).toBe('restricted'));
  act(() => {
    void hook.result.current.recheck();
  });
  await waitFor(() => expect(hook.result.current.checking).toBe(true));
  expect(hook.result.current.standing).toBeUndefined();
  expect(hook.result.current.blocked).toBe(true);
  expect(read.mock.calls.at(-1)?.[0]?.minStandingRevision).toBe('42');
  await act(async () => reply(decision('normal', '43')));
  await waitFor(() => expect(hook.result.current.standing?.funding_state).toBe('normal'));
  expect(hook.result.current.blocked).toBe(false);
});

it('rejects older or contradictory revisions and accepts an equal renewed lease', async () => {
  const initial = decision('restricted');
  const read = vi
    .fn<Read>()
    .mockResolvedValueOnce(initial)
    .mockResolvedValueOnce(decision('normal', '41'))
    .mockResolvedValueOnce(decision('normal'))
    .mockResolvedValueOnce({
      enabled: true,
      standing: {
        ...initial.standing,
        valid_until_ms: String(Date.now() + 60_000),
      },
    });
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  await waitFor(() => expect(hook.result.current.standing?.funding_state).toBe('restricted'));
  for (const count of [2, 3]) {
    await act(async () => hook.result.current.recheck());
    expect(read).toHaveBeenCalledTimes(count);
    await waitFor(() => expect(hook.result.current.unavailable).toBe(true));
    expect(hook.result.current.standing).toBeUndefined();
  }
  await act(async () => hook.result.current.recheck());
  await waitFor(() => expect(hook.result.current.standing?.funding_state).toBe('restricted'));
  expect(hook.result.current.unavailable).toBe(false);
});

it('cancels the previous owner’s observation and bootstraps the new scope', async () => {
  let late!: (value: Reply) => void;
  const read = vi
    .fn<Read>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          late = resolve;
        }),
    )
    .mockResolvedValueOnce(decision('normal', '7', 'owner-b'));
  const source = { read };
  let epoch = 0;
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryIdentity value={{ ready: true, epoch, canRead: () => true }}>{children}</QueryIdentity>
  );
  const hook = renderHook(() => useSandboxStanding(source, true), { wrapper });
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  subject = 'owner-b';
  epoch++;
  hook.rerender();
  await waitFor(() => expect(hook.result.current.standing?.owner_ref.subject).toBe('owner-b'));
  expect(read.mock.calls[0]?.[0]?.signal?.aborted).toBe(true);
  expect(read.mock.calls[1]?.[0]?.minStandingRevision).toBeUndefined();
  await act(async () => late(decision('restricted', '80', 'owner-a')));
  expect(hook.result.current.standing?.owner_ref.subject).toBe('owner-b');
});

it('refreshes on foreground return and presents outages as unavailable', async () => {
  const read = vi
    .fn<Read>()
    .mockResolvedValueOnce(decision('restricted'))
    .mockRejectedValueOnce(new ApiError(503, 'Dependency unavailable'));
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  await waitFor(() => expect(hook.result.current.standing?.funding_state).toBe('restricted'));
  act(() => focusManager.setFocused(false));
  expect(hook.result.current.standing).toBeUndefined();
  expect(read).toHaveBeenCalledTimes(1);
  act(() => focusManager.setFocused(true));
  await waitFor(() => expect(hook.result.current.unavailable).toBe(true));
  expect(hook.result.current.standing).toBeUndefined();
  expect(hook.result.current.blocked).toBe(true);
});

it('keeps funding off while enablement is unknown and after initial standing errors', async () => {
  const read = vi.fn<Read>().mockRejectedValue(new ApiError(503, 'Dependency unavailable'));
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  expect(hook.result.current.enabled).toBe(false);
  await waitFor(() => expect(hook.result.current.checking).toBe(false));
  expect(read).toHaveBeenCalledOnce();
  expect(hook.result.current).toMatchObject({ enabled: false, unavailable: false, blocked: false });
});

it('withdraws enabled funding state after the service explicitly disables it', async () => {
  const read = vi
    .fn<Read>()
    .mockResolvedValueOnce(decision('restricted'))
    .mockResolvedValueOnce({ enabled: false });
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  await waitFor(() => expect(hook.result.current.blocked).toBe(true));
  await act(async () => hook.result.current.recheck());
  await waitFor(() =>
    expect(hook.result.current).toMatchObject({
      enabled: false,
      blocked: false,
      standing: undefined,
      previous: undefined,
    }),
  );
});

it('keeps normal spending blocked while retrying an unsuccessful standing read', async () => {
  const retry = deferred<Reply>();
  const read = vi
    .fn<Read>()
    .mockResolvedValueOnce(decision('normal'))
    .mockRejectedValueOnce(new ApiError(503, 'Dependency unavailable'))
    .mockReturnValueOnce(retry.promise);
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  await waitFor(() => expect(hook.result.current.standing?.funding_state).toBe('normal'));
  await act(async () => {
    await hook.result.current.recheck();
  });
  expect(hook.result.current.blocked).toBe(true);
  act(() => {
    void hook.result.current.recheck();
  });
  await waitFor(() => expect(hook.result.current.checking).toBe(true));
  expect(hook.result.current.blocked).toBe(true);
  await act(async () => retry.resolve(decision('normal', '44')));
  await waitFor(() => expect(hook.result.current.blocked).toBe(false));
});

it('does not reopen spending on a normal reading at the definitive refusal revision', async () => {
  const read = vi
    .fn<Read>()
    .mockResolvedValueOnce(decision('normal'))
    .mockResolvedValueOnce(decision('normal', '43'));
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  await waitFor(() => expect(hook.result.current.standing?.funding_state).toBe('normal'));
  act(() => hook.result.current.reportRefusal(fundingRefusal()));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(hook.result.current.checking).toBe(false));
  expect(hook.result.current.blocked).toBe(true);
});

it.each(['disabled', 'newer', 'owner change'] as const)(
  'fences a pre-discovery denial until %s without presenting billing before discovery',
  async (resolution) => {
    const first = deferred<Reply>();
    const recovery = deferred<Reply>();
    const read = vi
      .fn<Read>()
      .mockReturnValueOnce(first.promise)
      .mockResolvedValueOnce(decision('normal', '43'))
      .mockReturnValueOnce(recovery.promise);
    const source = { read };
    const hook = renderHook(() => useSandboxStanding(source, true));
    await waitFor(() => expect(read).toHaveBeenCalledOnce());
    act(() => hook.result.current.reportRefusal(fundingRefusal()));
    const write = vi.fn();
    if (hook.result.current.canSpend()) write();
    expect(write).not.toHaveBeenCalled();
    expect(hook.result.current.enabled).toBe(false);
    await waitFor(() => expect(hook.result.current.checking).toBe(false));
    expect(read).toHaveBeenCalledTimes(2);
    expect(hook.result.current.canSpend()).toBe(false);
    if (resolution === 'owner change') {
      subject = 'owner-b';
      recovery.resolve({ enabled: false });
      hook.rerender();
      await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
    } else {
      act(() => {
        void hook.result.current.recheck();
      });
      await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
      await act(async () =>
        recovery.resolve(resolution === 'disabled' ? { enabled: false } : decision('normal', '44')),
      );
    }
    await waitFor(() => expect(hook.result.current.canSpend()).toBe(true));
  },
);

it('keeps spending open during first discovery after an authority-free 503', async () => {
  const read = vi.fn<Read>().mockResolvedValue({ enabled: false });
  const source = { read };
  const hook = renderHook(() => useSandboxStanding(source, true));
  act(() => hook.result.current.reportRefusal(fundingRefusal(503)));
  expect(hook.result.current.canSpend()).toBe(true);
  await waitFor(() => expect(hook.result.current.checking).toBe(false));
  expect(hook.result.current.enabled).toBe(false);
  expect(hook.result.current.canSpend()).toBe(true);
});
