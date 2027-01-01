import { afterEach, expect, it, vi } from 'vitest';
import { startAgentReads, takeAgentStartupRead } from './agentStartupReads';

afterEach(() => {
  vi.unstubAllGlobals();
  window.history.replaceState(null, '', '/');
});

it('starts the five reads and transfers each at most once to the verified route and session', async () => {
  window.history.replaceState(null, '', '/agents/agt_open');
  const request = vi.fn<typeof fetch>(async () => Response.json({ items: [] }));
  vi.stubGlobal('fetch', request);
  const session = new AbortController();
  const reader = new AbortController();

  startAgentReads('agt_open', 'alice', session.signal);
  await vi.waitFor(() => {
    expect(request.mock.calls.map(([path]) => path).sort()).toEqual([
      '/api/v1/account/sandbox-standing',
      '/api/v1/agents/agt_open',
      '/api/v1/organizations',
      '/api/v1/resource-access/agent/agt_open',
      '/api/v1/sandboxes?exclude_retired=true',
    ]);
  });
  expect(
    takeAgentStartupRead(session.signal, 'bob', reader.signal, 'organizations'),
  ).toBeUndefined();
  expect(
    takeAgentStartupRead(new AbortController().signal, 'alice', reader.signal, 'organizations'),
  ).toBeUndefined();
  expect(
    takeAgentStartupRead(session.signal, 'alice', reader.signal, 'agent', 'agt_other'),
  ).toBeUndefined();
  const organizations = takeAgentStartupRead(
    session.signal,
    'alice',
    reader.signal,
    'organizations',
  );
  await expect(organizations).resolves.toEqual({ items: [] });
  expect(
    takeAgentStartupRead(session.signal, 'alice', reader.signal, 'organizations'),
  ).toBeUndefined();

  window.history.replaceState(null, '', '/agents/agt_other');
  expect(takeAgentStartupRead(session.signal, 'alice', reader.signal, 'sandboxes')).toBeUndefined();
  window.history.replaceState(null, '', '/agents/agt_open');
  session.abort();
  expect(takeAgentStartupRead(session.signal, 'alice', reader.signal, 'sandboxes')).toBeUndefined();
});

it('cancels an adopted pending reply when that verified session retires', async () => {
  window.history.replaceState(null, '', '/agents/agt_open');
  const request = vi.fn(() => new Promise<Response>(() => undefined));
  vi.stubGlobal('fetch', request);
  const session = new AbortController();
  const reader = new AbortController();

  startAgentReads('agt_open', 'alice', session.signal);
  const reply = takeAgentStartupRead(session.signal, 'alice', reader.signal, 'organizations');
  expect(reply).toBeDefined();
  await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(5));
  session.abort();
  await expect(reply).rejects.toMatchObject({ name: 'AbortError' });
});
