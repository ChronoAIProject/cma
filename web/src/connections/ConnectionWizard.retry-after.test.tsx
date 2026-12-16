import { performance as wallClock } from 'node:perf_hooks';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ConnectionWizard } from './ConnectionWizard';
import type { ConnectionReport, ConnectionTarget } from './client';

vi.mock('./ConnectionWizardContent', async () => {
  const { ConnectionWizardView } = await import('./ConnectionWizardView');
  return { ConnectionWizardContent: ConnectionWizardView };
});

const wallNow = wallClock.now.bind(wallClock);
const target: ConnectionTarget = { type: 'agent', id: 'synthetic-agent' };
const ready: ConnectionReport = {
  owner: 'synthetic-owner',
  ready: true,
  checked_at: '2026-12-04T00:00:00Z',
  services: [],
};
let startedAt = 0;

beforeEach(() => {
  startedAt = wallNow();
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date', 'performance'],
  });
  vi.setSystemTime(new Date('2026-12-04T00:00:00Z'));
  vi.stubEnv('VITE_CONNECTION_INTENT_RECOVERY_ENABLED', 'false');
  sessionStorage.clear();
  vi.spyOn(window, 'open').mockReturnValue(null);
});
afterEach(() => {
  try {
    cleanup();
    vi.clearAllTimers();
  } finally {
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
    sessionStorage.clear();
  }
  expect(wallNow() - startedAt).toBeLessThan(4999);
});

const flush = () => act(async () => {});
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const unavailable = (after?: string, status = 503) =>
  new Response(JSON.stringify({ code: 'identity_unavailable', retryable: true }), {
    status,
    headers: {
      'Content-Type': 'application/problem+json',
      ...(after === undefined ? {} : { 'Retry-After': after }),
    },
  });
function responses(after?: string, status = 503) {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(unavailable(after, status))
    .mockImplementation(async () => Response.json(ready));
  vi.stubGlobal('fetch', fetch);
  return fetch;
}

it('shows the remaining server wait, retains it on Verify again, and clears it on success', async () => {
  const fetch = responses('90');
  render(<ConnectionWizard target={target} onReady={vi.fn()} />);
  await flush();
  expect(screen.getByText(/Connection verification is temporarily unavailable/)).toHaveTextContent(
    'Retrying in 90 seconds',
  );
  await advance(1000);
  expect(screen.getByText(/Retrying in 89 seconds/)).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Verify again' }));
  await flush();
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(screen.getByText(/Retrying in 89 seconds/)).toBeVisible();
  await advance(89_000);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(screen.queryByText(/Retrying in/)).not.toBeInTheDocument();
});

it('updates the countdown when the next poll receives another server floor', async () => {
  const fetch = responses('1');
  fetch.mockResolvedValueOnce(unavailable('90'));
  render(<ConnectionWizard target={target} onReady={vi.fn()} />);
  await flush();
  await advance(1000);
  expect(screen.queryByText(/Retrying in/)).not.toBeInTheDocument();
  await advance(3000);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(screen.getByText(/Retrying in 90 seconds/)).toBeVisible();
  await advance(90_000);
  expect(fetch).toHaveBeenCalledTimes(3);
  expect(screen.queryByText(/Retrying in/)).not.toBeInTheDocument();
});

it.each([
  [503, '90', 'false'],
  [503, '90', 'true'],
  [503, 'Fri, 04 Dec 2026 00:01:30 GMT', 'false'],
  [503, 'Fri, 04 Dec 2026 00:01:30 GMT', 'true'],
  [429, '90', 'false'],
  [429, '90', 'true'],
  [429, 'Fri, 04 Dec 2026 00:01:30 GMT', 'false'],
  [429, 'Fri, 04 Dec 2026 00:01:30 GMT', 'true'],
])(
  'waits the full HTTP %s header %s with recovery=%s',
  async (status, after, recovery) => {
    vi.stubEnv('VITE_CONNECTION_INTENT_RECOVERY_ENABLED', recovery);
    const fetch = responses(after, status);
    const onReady = vi.fn();
    render(<ConnectionWizard target={target} onReady={onReady} />);
    await flush();
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(screen.getByRole('alert')).toHaveTextContent(
      status === 429 ? 'The service is busy' : 'The connection could not be verified',
    );
    await advance(4000);
    expect(fetch).toHaveBeenCalledTimes(1);
    await advance(85_999);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(onReady).not.toHaveBeenCalled();
    await advance(1);
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(onReady).toHaveBeenCalledExactlyOnceWith(ready);
    for (const [url, options] of fetch.mock.calls) {
      expect(url).toBe('/auth/connections/check');
      expect(options?.method).toBe('POST');
      expect(JSON.parse(options?.body as string)).toEqual({ target });
      expect(options?.signal).toBeInstanceOf(AbortSignal);
    }
    expect(window.open).not.toHaveBeenCalled();
    await advance(90_000);
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(onReady).toHaveBeenCalledOnce();
  },
  4999,
);

it('keeps Verify again behind the original monotonic deadline', async () => {
  const fetch = responses('90');
  const onReady = vi.fn();
  render(<ConnectionWizard target={target} onReady={onReady} />);
  await flush();
  await advance(4000);
  expect(fetch).toHaveBeenCalledTimes(1);
  vi.setSystemTime(new Date('2036-12-04T00:00:00Z'));
  const retry = screen.getByRole('button', { name: 'Verify again' });
  await act(async () => {
    fireEvent.click(retry);
    fireEvent.click(retry);
  });
  expect(fetch).toHaveBeenCalledTimes(1);
  await advance(85_999);
  expect(fetch).toHaveBeenCalledTimes(1);
  await advance(1);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(onReady).toHaveBeenCalledExactlyOnceWith(ready);
  await advance(90_000);
  expect(fetch).toHaveBeenCalledTimes(2);
}, 4999);

it('allows manual recovery after the floor, before local backoff expires', async () => {
  const fetch = responses('1');
  const onReady = vi.fn();
  render(<ConnectionWizard target={target} onReady={onReady} />);
  await flush();
  await advance(1000);
  expect(fetch).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole('button', { name: 'Verify again' }));
  await flush();
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(onReady).toHaveBeenCalledExactlyOnceWith(ready);
  await advance(4000);
  expect(fetch).toHaveBeenCalledTimes(2);
}, 4999);

it.each([undefined, '1', 'bad-header', '0', '-1', '2147484'])(
  'retains local 4/8/15 second backoff for header %s',
  async (after) => {
    const fetch = vi
      .fn<typeof globalThis.fetch>()
      .mockImplementation(async () => unavailable(after));
    vi.stubGlobal('fetch', fetch);
    render(<ConnectionWizard target={target} onReady={vi.fn()} />);
    await flush();
    let calls = 1;
    for (const delay of [4000, 8000, 15000, 15000]) {
      await advance(delay - 1);
      expect(fetch).toHaveBeenCalledTimes(calls);
      await advance(1);
      expect(fetch).toHaveBeenCalledTimes(++calls);
    }
  },
  4999,
);

it('returns to the normal 2 second poll after a successful unready report', async () => {
  const fetch = responses('90');
  fetch.mockResolvedValueOnce(Response.json({ ...ready, ready: false }));
  const onReady = vi.fn();
  render(<ConnectionWizard target={target} onReady={onReady} />);
  await flush();
  await advance(90_000);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(onReady).not.toHaveBeenCalled();
  await advance(1999);
  expect(fetch).toHaveBeenCalledTimes(2);
  await advance(1);
  expect(fetch).toHaveBeenCalledTimes(3);
  expect(onReady).toHaveBeenCalledExactlyOnceWith(ready);
}, 4999);

it('clears the pending floor timer when the wizard closes', async () => {
  const fetch = responses('90');
  const onReady = vi.fn();
  const view = render(<ConnectionWizard target={target} onReady={onReady} />);
  await flush();
  view.unmount();
  expect(vi.getTimerCount()).toBe(0);
  await advance(90_000);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(onReady).not.toHaveBeenCalled();
}, 4999);

it('lets Cancel close the wizard during the server wait without retrying', async () => {
  const fetch = responses('90');
  const onReady = vi.fn();
  const onCancel = vi.fn(() => view.unmount());
  const view = render(<ConnectionWizard target={target} onReady={onReady} onCancel={onCancel} />);
  await flush();
  expect(screen.getByText(/Retrying in 90 seconds/)).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(onCancel).toHaveBeenCalledOnce();
  await advance(0);
  expect(vi.getTimerCount()).toBe(0);
  await advance(90_000);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(onReady).not.toHaveBeenCalled();
}, 4999);

it('does not impose the old owner floor on a new owner generation', async () => {
  const fetch = responses('90');
  const nextReady = { ...ready, owner: 'synthetic-next-owner' };
  fetch.mockResolvedValueOnce(Response.json(nextReady));
  const onReady = vi.fn();
  const view = render(
    <ConnectionWizard target={target} expectedOwner={ready.owner} onReady={onReady} />,
  );
  await flush();
  view.rerender(
    <ConnectionWizard target={target} expectedOwner={nextReady.owner} onReady={onReady} />,
  );
  await flush();
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(onReady).toHaveBeenCalledExactlyOnceWith(nextReady);
  await advance(90_000);
  expect(fetch).toHaveBeenCalledTimes(2);
}, 4999);
