import { ApiError, ProtocolError, TransportError } from '@cma/client';
import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import type { AgentSkillsView } from '../api/client';
import * as serviceAuthorization from '../auth/serviceAuthorization';
import { agentClient } from '../test/agent';
import { referenceClient } from '../test/references';
import { deferred } from '../data/testing/deferred.test-support';
import { SkillsSettings } from './SkillsSettings';

const privateBody = '<html>synthetic-private-body</html>';
const empty: AgentSkillsView = { items: [], pending: false, can_install: true };
const skill = { id: 'typescript', name: 'TypeScript', versions: ['1.2'] };
const page = { items: [skill], next: 'page-two' };
const installed: AgentSkillsView = {
  ...empty,
  items: [
    { id: 'saved', name: 'Saved skill', version: '1.0', source: 'ornn', status: 'installed' },
  ],
};
function fixture() {
  const profiles = referenceClient();
  const search = vi.fn().mockResolvedValue(page);
  const read = vi.fn().mockResolvedValue(installed);
  const install = vi.fn().mockResolvedValue(empty);
  const client = agentClient({ readAgentSkills: read, installAgentSkill: install });
  const profileClient = {
    ...profiles,
    authoring: { ...profiles.authoring!, searchSkills: search },
  };
  const view = (agentId = 'agent-one', viewerId = 'owner-one', active = true, busy = false) => (
    <CmaClientProvider client={client} profiles={profileClient}>
      <SkillsSettings agentId={agentId} viewerId={viewerId} active={active} busy={busy} />
    </CmaClientProvider>
  );
  return { search, read, install, view };
}
const open = () => userEvent.click(screen.getByText('Add skills', { selector: 'summary' }));
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each([
  [new ApiError(401, privateBody, 'not_authenticated', 'local-request'), /Sign in again/, false],
  [new ApiError(403, privateBody, 'forbidden', 'local-request'), /do not have permission/, false],
  [
    new ApiError(429, privateBody, 'rate_limited', 'local-request', 3000),
    /Too many catalog requests/,
    true,
  ],
  [
    new ApiError(503, privateBody, 'profile_skills_unavailable', 'local-request'),
    /temporarily unavailable/,
    true,
  ],
  [new TransportError(privateBody), /could not be reached/, true],
  [new ProtocolError(privateBody), /invalid response/, true],
])(
  'shows distinct safe initial failures and preserves installed skills %#',
  async (failure, message, retry) => {
    const f = fixture();
    f.search.mockRejectedValue(failure);
    const logs = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    render(f.view());
    await open();
    expect(screen.getByRole('textbox', { name: 'Search available Ornn skills' })).toBeDisabled();
    await screen.findByText(message);
    expect(screen.getByText('Saved skill')).toBeVisible();
    expect(screen.queryByText('No matching Ornn skills.')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Retry Ornn catalog' }) !== null).toBe(retry);
    if (failure instanceof ApiError) {
      expect(screen.getByText(`HTTP status: ${failure.status}`)).toBeVisible();
      expect(screen.getByText('Request ID: local-request')).toBeVisible();
      if (failure.status === 429)
        expect(screen.getByRole('button', { name: 'Retry Ornn catalog' })).toBeDisabled();
    }
    expect(document.body.innerHTML).not.toContain('synthetic-private-body');
    expect(JSON.stringify(logs.mock.calls)).not.toContain('synthetic-private-body');
    expect(f.install).not.toHaveBeenCalled();
  },
);

it('keeps repeated failures distinct from empty success and restores search and installation', async () => {
  const f = fixture();
  f.search
    .mockRejectedValueOnce(new ApiError(503, privateBody))
    .mockRejectedValueOnce(new ProtocolError(privateBody))
    .mockResolvedValueOnce({ items: [] });
  render(f.view());
  await open();
  await userEvent.click(await screen.findByRole('button', { name: 'Retry Ornn catalog' }));
  await screen.findByText(/invalid response/);
  expect(screen.queryByText('No matching Ornn skills.')).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole('button', { name: 'Retry Ornn catalog' }));
  await screen.findByText('No matching Ornn skills.');
  const search = screen.getByRole('textbox', { name: 'Search available Ornn skills' });
  expect(search).toBeEnabled();
  await userEvent.type(search, 'typescript');
  expect(await screen.findByRole('button', { name: 'Install TypeScript' })).toBeEnabled();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(f.install).not.toHaveBeenCalled();
});

it('requests Ornn consent for the selected Agent and loads the catalog on return', async () => {
  const f = fixture();
  f.search.mockRejectedValue(
    new ApiError(403, privateBody, 'skill_catalog_authorization_required'),
  );
  const consentUrl = 'https://provider.example/consent';
  const start = vi
    .spyOn(serviceAuthorization, 'startServiceAuthorization')
    .mockRejectedValueOnce(new Error('synthetic failure'))
    .mockResolvedValueOnce(consentUrl);
  const navigate = vi
    .spyOn(serviceAuthorization, 'navigateToServiceAuthorization')
    .mockImplementation(() => undefined);
  const view = render(f.view());
  await open();
  const authorize = await screen.findByRole('button', { name: 'Authorize Ornn access' });
  expect(screen.getByRole('textbox', { name: 'Search available Ornn skills' })).toBeDisabled();
  expect(screen.queryByRole('button', { name: 'Retry Ornn catalog' })).toBeNull();
  expect(start).not.toHaveBeenCalled();
  await userEvent.click(authorize);
  await screen.findByText(/Ornn authorization could not start/);
  expect(screen.getByRole('link', { name: 'sign in again' })).toHaveAttribute(
    'href',
    expect.stringContaining('return_to=%2Fagents%2Fagent-one'),
  );
  await userEvent.click(authorize);
  expect(start).toHaveBeenLastCalledWith(
    { type: 'agent', id: 'agent-one' },
    'owner-one',
    '/agents/agent-one',
    expect.any(AbortSignal),
    'skill_catalog',
  );
  expect(navigate).toHaveBeenCalledOnce();
  expect(navigate).toHaveBeenCalledWith(window, consentUrl);
  expect(f.install).not.toHaveBeenCalled();

  view.unmount();
  f.search.mockResolvedValue(page);
  render(f.view());
  await open();
  const search = screen.getByRole('textbox', { name: 'Search available Ornn skills' });
  expect(await screen.findByRole('button', { name: 'Install TypeScript' })).toBeEnabled();
  expect(search).toBeEnabled();
  await userEvent.type(search, 'typescript');
  await waitFor(() => expect(f.search).toHaveBeenLastCalledWith('typescript', expect.anything()));
  expect(screen.queryByRole('alert')).toBeNull();
});

for (const { name, status } of [
  {
    name: 'keeps installed read failures independent from a successful catalog',
    status: undefined,
  },
  ...[401, 403, 404].map((status) => ({
    name: `keeps installed read failures independent from a successful catalog (HTTP ${status})`,
    status,
  })),
]) {
  it(name, async () => {
    const f = fixture();
    f.read.mockRejectedValue(
      status === undefined
        ? new Error('Installed status unavailable')
        : new ApiError(status, 'Installed status unavailable'),
    );
    render(f.view());
    await open();
    await screen.findByText('Skill installation status could not be loaded.');
    expect(screen.queryByText('Installed status unavailable')).not.toBeInTheDocument();
    expect(await screen.findByRole('button', { name: 'Install TypeScript' })).toBeDisabled();
    expect(screen.getByRole('textbox', { name: 'Search available Ornn skills' })).toBeEnabled();
    expect(screen.queryByText('Loading Agent skills…')).not.toBeInTheDocument();
    f.read.mockResolvedValue(empty);
    await userEvent.click(screen.getByRole('button', { name: 'Refresh skill status' }));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Install TypeScript' })).toBeEnabled(),
    );
    expect(f.read).toHaveBeenCalledTimes(2);
  });
}

it('discards the previously observed skills after access is refused', async () => {
  const f = fixture();
  const { rerender } = render(f.view());
  expect(await screen.findByText('Saved skill')).toBeVisible();
  f.read.mockRejectedValue(new ApiError(403, 'Synthetic access refusal'));
  rerender(f.view('agent-one', 'owner-one', true, true));
  expect(await screen.findByRole('alert')).toBeVisible();
  expect(screen.queryByText('Saved skill')).not.toBeInTheDocument();
  f.read.mockRejectedValue(new TransportError(privateBody));
  await userEvent.click(screen.getByRole('button', { name: 'Refresh skill status' }));
  await waitFor(() => expect(f.read).toHaveBeenCalledTimes(3));
  expect(screen.queryByText('Saved skill')).not.toBeInTheDocument();
  expect(screen.queryByText(privateBody)).not.toBeInTheDocument();
  expect(f.install).not.toHaveBeenCalled();
});

it('observes pending installation on the operation cadence and stops after settlement', async () => {
  vi.useFakeTimers();
  const f = fixture();
  f.read.mockResolvedValueOnce({ ...empty, pending: true }).mockResolvedValue(installed);
  render(f.view());
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(screen.getByText('Waiting for the Agent to confirm installation.')).toBeVisible();
  await act(() => vi.advanceTimersByTimeAsync(1_999));
  expect(f.read).toHaveBeenCalledTimes(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(f.read).toHaveBeenCalledTimes(2);
  expect(screen.getByText('Saved skill')).toBeVisible();
  await act(() => vi.advanceTimersByTimeAsync(15_000));
  expect(f.read).toHaveBeenCalledTimes(2);
});

it('respects the installed-skills Retry-After floor before observing recovery', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const f = fixture();
  f.read.mockRejectedValueOnce(new ApiError(429, privateBody, 'rate_limited', undefined, 4_000));
  render(f.view());
  await act(async () => {});
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(f.read).toHaveBeenCalledTimes(1);
  expect(screen.getByText('Skill installation status could not be loaded.')).toBeVisible();
  await act(() => vi.advanceTimersByTimeAsync(3_999));
  expect(f.read).toHaveBeenCalledTimes(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(f.read).toHaveBeenCalledTimes(2);
  expect(screen.getByText('Saved skill')).toBeVisible();
});

it('cancels an in-flight installed-skills read when the view becomes inactive', async () => {
  const f = fixture();
  const pending = deferred<AgentSkillsView>();
  f.read.mockReturnValueOnce(pending.promise);
  const view = render(f.view());
  await waitFor(() => expect(f.read).toHaveBeenCalledOnce());
  const signal = f.read.mock.calls[0]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  view.rerender(f.view('agent-one', 'owner-one', false));
  expect(signal?.aborted).toBe(true);
  await act(async () => pending.resolve(installed));
  expect(screen.queryByText('Saved skill')).not.toBeInTheDocument();
});

it('does not display the old client snapshot while a replacement client reads', async () => {
  const previous = fixture();
  const replacement = fixture();
  let finish!: (value: AgentSkillsView) => void;
  replacement.read.mockReturnValue(
    new Promise<AgentSkillsView>((resolve) => {
      finish = resolve;
    }),
  );
  const view = render(previous.view());
  expect(await screen.findByText('Saved skill')).toBeVisible();

  view.rerender(replacement.view());
  expect(screen.queryByText('Saved skill')).not.toBeInTheDocument();
  await waitFor(() => expect(replacement.read).toHaveBeenCalledOnce());
  await act(async () => finish(empty));
  expect(screen.queryByText('Saved skill')).not.toBeInTheDocument();
});

it('catalog page recovery cannot resubmit or replace an uncertain installation intent', async () => {
  const f = fixture();
  f.install.mockRejectedValueOnce(new Error('Unknown install result')).mockResolvedValue(empty);
  f.search
    .mockResolvedValueOnce(page)
    .mockRejectedValueOnce(new ApiError(503, privateBody))
    .mockResolvedValue({ items: [skill], next: undefined });
  const random = vi.spyOn(crypto, 'randomUUID');
  render(f.view());
  await open();
  await userEvent.click(await screen.findByRole('button', { name: 'Install TypeScript' }));
  await screen.findByText('Unknown install result');
  const generated = random.mock.calls.length;
  await userEvent.click(screen.getByRole('button', { name: 'More Ornn skills' }));
  await userEvent.click(await screen.findByRole('button', { name: 'Retry skill page' }));
  await waitFor(() =>
    expect(screen.queryByText(/temporarily unavailable/)).not.toBeInTheDocument(),
  );
  await waitFor(() => expect(f.search).toHaveBeenCalledTimes(3));
  expect(f.install).toHaveBeenCalledTimes(1);
  expect(random).toHaveBeenCalledTimes(generated);
  expect(
    within(screen.getByRole('list', { name: 'Available Ornn skills' })).getAllByRole('listitem'),
  ).toHaveLength(1);
  await userEvent.click(screen.getByRole('button', { name: 'Retry installation' }));
  await waitFor(() => expect(f.install).toHaveBeenCalledTimes(2));
  expect(f.install.mock.calls[1]?.slice(0, 2)).toEqual(f.install.mock.calls[0]?.slice(0, 2));
  expect(f.install.mock.calls[1]?.[2].idempotencyKey).toBe(
    f.install.mock.calls[0]?.[2].idempotencyKey,
  );
});

it.each(['owner', 'agent'])(
  'clears scoped state and aborts late requests on %s changes',
  async (scope) => {
    const f = fixture();
    let complete!: (value: typeof page) => void;
    f.search.mockReturnValueOnce(
      new Promise((resolve) => {
        complete = resolve;
      }),
    );
    const { rerender, unmount } = render(f.view());
    await open();
    await waitFor(() => expect(f.search).toHaveBeenCalledTimes(1));
    const signal = f.search.mock.calls[0]?.[1].signal as AbortSignal;
    rerender(
      f.view(
        scope === 'agent' ? 'agent-two' : 'agent-one',
        scope === 'owner' ? 'owner-two' : 'owner-one',
      ),
    );
    expect(signal.aborted).toBe(true);
    await open();
    await screen.findByRole('button', { name: 'Install TypeScript' });
    await act(async () =>
      complete({ items: [{ ...skill, id: 'old', name: 'Old private skill' }], next: 'old-page' }),
    );
    expect(screen.queryByText('Old private skill')).not.toBeInTheDocument();
    expect(f.install).not.toHaveBeenCalled();
    f.search.mockImplementationOnce(() => new Promise(() => {}));
    await userEvent.type(
      screen.getByRole('textbox', { name: 'Search available Ornn skills' }),
      'new',
    );
    await waitFor(() => expect(f.search).toHaveBeenCalledTimes(3));
    const unmounted = f.search.mock.calls[2]?.[1].signal;
    unmount();
    expect(unmounted?.aborted).toBe(true);
  },
);

it('clears an uncertain install error when installed-state refresh confirms that exact intent', async () => {
  const f = fixture();
  f.install.mockRejectedValue(new Error('Unknown install result'));
  const { rerender } = render(f.view());
  await open();
  await userEvent.click(await screen.findByRole('button', { name: 'Install TypeScript' }));
  await screen.findByText('Unknown install result');
  f.read.mockResolvedValue({
    ...empty,
    items: [{ id: 'typescript', version: '1.2', source: 'ornn', status: 'installed' }],
  });
  rerender(f.view('agent-one', 'owner-one', false));
  rerender(f.view());
  await screen.findByText('1.2 · Installed');
  expect(screen.queryByText('Unknown install result')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Retry installation' })).not.toBeInTheDocument();
  expect(f.install).toHaveBeenCalledTimes(1);
});

it.each(['success', 'failure'] as const)(
  'ignores a late install %s after observation confirms it',
  async (outcome) => {
    const f = fixture();
    const request = deferred<AgentSkillsView>();
    f.install.mockReturnValueOnce(request.promise);
    const { rerender } = render(f.view());
    await open();
    await userEvent.click(await screen.findByRole('button', { name: 'Install TypeScript' }));
    f.read.mockResolvedValue({
      ...empty,
      items: [{ id: 'typescript', version: '1.2', source: 'ornn', status: 'installed' }],
    });
    rerender(f.view('agent-one', 'owner-one', true, true));
    await screen.findByText('1.2 · Installed');
    await act(async () => {
      if (outcome === 'success') request.resolve(empty);
      else request.reject(new Error('Late install failure'));
    });
    expect(screen.getByText('1.2 · Installed')).toBeVisible();
    expect(screen.queryByText('Late install failure')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Retry installation' })).not.toBeInTheDocument();
  },
);

it('retains search and a chosen version across catalog page failure and retry', async () => {
  const f = fixture();
  const versions = { ...skill, versions: ['1.2', '1.1'] };
  f.search.mockResolvedValue({ items: [versions], next: 'page-two' });
  render(f.view());
  await open();
  const search = screen.getByRole('textbox', { name: 'Search available Ornn skills' });
  await waitFor(() => expect(search).toBeEnabled());
  await userEvent.type(search, 'typescript');
  await waitFor(() => expect(f.search).toHaveBeenLastCalledWith('typescript', expect.anything()));
  const picker = await screen.findByRole('button', { name: 'Version for TypeScript' });
  await waitFor(() => expect(picker).toBeEnabled());
  await userEvent.click(picker);
  await userEvent.click(screen.getByRole('option', { name: '1.1' }));
  f.search.mockRejectedValueOnce(new ApiError(503, privateBody));
  await userEvent.click(screen.getByRole('button', { name: 'More Ornn skills' }));
  expect(
    await screen.findByRole('heading', { name: 'Couldn’t load the skills catalog' }),
  ).toBeVisible();
  expect(picker).toHaveTextContent('1.1');
  expect(search).toHaveValue('typescript');
  expect(screen.getByRole('button', { name: 'Install TypeScript' })).toBeDisabled();
  f.search.mockResolvedValue({ items: [], next: undefined });
  await userEvent.click(screen.getByRole('button', { name: 'Retry skill page' }));
  await waitFor(() => expect(picker).toBeEnabled());
  expect(picker).toHaveTextContent('1.1');
  expect(search).toHaveValue('typescript');
  expect(f.install).not.toHaveBeenCalled();
});

it('announces the latest search result and keeps focus through empty results and failure', async () => {
  const f = fixture();
  const user = userEvent.setup();
  let finishOld!: (result: { items: (typeof skill)[] }) => void;
  const oldResult = new Promise<{ items: (typeof skill)[] }>((resolve) => {
    finishOld = resolve;
  });
  f.search.mockImplementation((query: string) => {
    switch (query) {
      case 'old':
        return oldResult;
      case 'missing':
        return Promise.resolve({ items: [] });
      case 'offline':
        return Promise.reject(new ApiError(503, privateBody));
      default:
        return Promise.resolve({ items: [skill] });
    }
  });
  render(f.view());
  await open();
  const search = screen.getByRole('textbox', { name: 'Search available Ornn skills' });
  await screen.findByRole('button', { name: 'Install TypeScript' });
  const status = screen.getByRole('status');
  expect(status).toHaveTextContent('1 skill');
  await user.type(search, 'old');
  await waitFor(() => expect(f.search).toHaveBeenLastCalledWith('old', expect.anything()));
  await user.clear(search);
  await user.type(search, 'missing');
  await waitFor(() => expect(status).toHaveTextContent('No matching Ornn skills.'));
  await act(async () => finishOld({ items: [{ ...skill, name: 'Stale skill' }] }));
  expect(screen.queryByText('Stale skill')).not.toBeInTheDocument();
  expect(search).toHaveFocus();
  await user.clear(search);
  await user.type(search, 'offline');
  expect(await screen.findByRole('alert')).toHaveTextContent('temporarily unavailable');
  expect(status).not.toHaveTextContent('No matching');
  expect(search).toHaveFocus();
  await user.clear(search);
  await waitFor(() => expect(status).toHaveTextContent('1 skill'));
  expect(screen.getByRole('status')).toBe(status);
  expect(search).toHaveFocus();
});

it('keeps a focused search readable when catalog access is refused', async () => {
  const f = fixture();
  const user = userEvent.setup();
  f.search.mockResolvedValueOnce(page).mockRejectedValue(new ApiError(403, privateBody));
  render(f.view());
  await open();
  await screen.findByRole('button', { name: 'Install TypeScript' });
  const search = screen.getByRole('textbox', { name: 'Search available Ornn skills' });
  await user.type(search, 'blocked');
  expect(await screen.findByRole('alert')).toHaveTextContent('do not have permission');
  expect(search).toHaveFocus();
  expect(search).toHaveAttribute('readonly');
  await user.keyboard('more');
  expect(search).toHaveValue('blocked');
  expect(f.search).toHaveBeenCalledTimes(2);
});
