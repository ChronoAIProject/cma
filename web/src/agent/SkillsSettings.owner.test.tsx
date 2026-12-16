import { createClient } from '@cma/client';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { agentSkillsClient } from '../api/rest/agentSkills';
import { agentClient } from '../test/agent';
import { SkillsSettings } from './SkillsSettings';

const ready = { items: [], pending: false, can_install: true };
const refused = (code = 'agent_owner_unavailable') =>
  Response.json(
    { code, detail: 'Agent skills are unavailable.' },
    { status: 503, headers: { 'Retry-After': '1' } },
  );

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

function openSkills(ids: string[]) {
  const client = agentClient(agentSkillsClient(createClient().agents));
  const draw = (busy: boolean) => (
    <CmaClientProvider client={client}>
      {ids.map((id) => (
        <SkillsSettings key={id} agentId={id} active busy={busy} />
      ))}
    </CmaClientProvider>
  );
  const view = render(draw(false));
  return { ...view, setBusy: (busy: boolean) => view.rerender(draw(busy)) };
}

async function advance(ms: number) {
  await act(() => vi.advanceTimersByTimeAsync(ms));
}

it.each(['foreground', 'manual'] as const)(
  'refreshes a retained, disabled skill view on %s demand without idle polls',
  async (trigger) => {
    const item = { id: 'research', version: '1.2', source: 'ornn', status: 'installed' };
    const reason = 'Skills can be installed when this Agent is ready and idle.';
    const retained = {
      items: [item],
      can_install: false,
      pending: false,
      unavailable_reason: reason,
    };
    const fetch = vi
      .fn<typeof globalThis.fetch>()
      .mockImplementation(async () => Response.json(retained));
    vi.stubGlobal('fetch', fetch);
    const view = openSkills(['one']);
    await advance(300_000);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(screen.getByText('1.2 · Installed')).toBeVisible();
    expect(screen.getByText(reason)).toBeVisible();

    const refresh = () => {
      if (trigger === 'manual')
        fireEvent.click(screen.getByRole('button', { name: 'Refresh skill status' }));
      else {
        fireEvent(document, new Event('visibilitychange'));
        fireEvent.focus(window);
      }
    };
    refresh();
    await advance(300_000);
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(screen.getByText(reason)).toBeVisible();

    fetch.mockImplementation(async () => Response.json({ ...ready, items: [item] }));
    refresh();
    await advance(1000);
    expect(fetch).toHaveBeenCalledTimes(3);
    expect(screen.queryByText(reason)).toBeNull();
    expect(screen.getByText('1.2 · Installed')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Refresh skill status' })).toBeNull();
    fireEvent.focus(window);
    await advance(300_000);
    expect(fetch).toHaveBeenCalledTimes(3);
    for (const [path, init] of fetch.mock.calls) {
      expect(path).toBe('/api/v1/agents/one/skills');
      expect(init?.method ?? 'GET').toBe('GET');
    }
    view.unmount();
  },
);

it('bounds unattended owner refusals per Agent and reads again on foreground recovery', async () => {
  const ids = ['one', 'two', 'three', 'four', 'five'];
  const fetch = vi
    .fn<(path: string) => Promise<Response>>()
    .mockImplementation(() => Promise.resolve(refused()));
  vi.stubGlobal('fetch', fetch);
  const view = openSkills(ids);
  await advance(96_000);
  expect(
    ids.map(
      (id) => fetch.mock.calls.filter(([path]) => path === `/api/v1/agents/${id}/skills`).length,
    ),
  ).toEqual([3, 3, 3, 3, 3]);
  expect(screen.getAllByRole('button', { name: 'Refresh skill status' })).toHaveLength(5);

  fetch.mockImplementation(() => Promise.resolve(Response.json(ready)));
  fireEvent.focus(window);
  await advance(10);
  expect(fetch).toHaveBeenCalledTimes(20);
  expect(screen.queryByRole('button', { name: 'Refresh skill status' })).toBeNull();
  view.unmount();
  await advance(96_000);
  expect(fetch).toHaveBeenCalledTimes(20);
});

it('recovers an initial owner refusal automatically after Retry-After', async () => {
  const fetch = vi.fn(() => Promise.resolve(Response.json(ready))).mockResolvedValueOnce(refused());
  vi.stubGlobal('fetch', fetch);
  openSkills(['one']);
  await advance(999);
  expect(fetch).toHaveBeenCalledTimes(1);
  await advance(1);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(screen.getByText('No additional skills installed.')).toBeVisible();
});

it.each(['busy-state event', 'foreground'] as const)(
  'fences a withdrawn skill read on %s but allows explicit recovery',
  async (trigger) => {
    const fetch = vi
      .fn(async () => Response.json(ready))
      .mockResolvedValueOnce(
        Response.json({ detail: 'The resource has been withdrawn.' }, { status: 410 }),
      );
    vi.stubGlobal('fetch', fetch);
    const view = openSkills(['one']);
    await advance(30_000);
    expect(fetch).toHaveBeenCalledTimes(1);

    if (trigger === 'busy-state event') view.setBusy(true);
    else fireEvent.focus(window);
    await advance(30_000);
    expect(fetch).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole('button', { name: 'Refresh skill status' }));
    await advance(0);
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(screen.getByText('No additional skills installed.')).toBeVisible();
  },
);

it('recovers a pending installation after headerless 503 responses', async () => {
  const failedRead = () =>
    Response.json(
      { code: 'instance_service_unavailable', detail: 'Agent skills are unavailable.' },
      { status: 503 },
    );
  const fetch = vi
    .fn(async () => Response.json(ready))
    .mockResolvedValueOnce(Response.json({ ...ready, pending: true, can_install: false }))
    .mockResolvedValueOnce(failedRead())
    .mockResolvedValueOnce(failedRead());
  vi.stubGlobal('fetch', fetch);
  openSkills(['one']);
  await advance(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  await advance(2_000);
  expect(fetch).toHaveBeenCalledTimes(2);
  await advance(60_000);
  expect(fetch).toHaveBeenCalledTimes(4);
  expect(screen.getByText('No additional skills installed.')).toBeVisible();
});

it.each(['pending installation', 'other service failure'])(
  'continues observing a %s through recovery',
  async (scenario) => {
    const pending = scenario === 'pending installation';
    const fetch = vi.fn(() =>
      Promise.resolve(
        refused(pending ? 'agent_owner_unavailable' : 'instance_service_unavailable'),
      ),
    );
    if (pending)
      fetch.mockResolvedValueOnce(Response.json({ ...ready, pending: true, can_install: false }));
    vi.stubGlobal('fetch', fetch);
    openSkills(['one']);
    await advance(0);
    await advance(10_000);
    expect(fetch).toHaveBeenCalledTimes(pending ? 5 : 4);
    fetch.mockImplementation(() => Promise.resolve(Response.json(ready)));
    await advance(10_000);
    expect(screen.queryByRole('button', { name: 'Refresh skill status' })).toBeNull();
    expect(screen.getByText('No additional skills installed.')).toBeVisible();
  },
);
