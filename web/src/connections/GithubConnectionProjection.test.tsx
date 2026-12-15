import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useGithubConnectionReport } from '../data/connections/githubReport';
import { renderHookWithQueryClient } from '../test/query';
import { GitHubConnectionCard } from './GithubConnectionCard';
import type { ConnectionTarget } from './client';
import { parseGitHubConnectionReport } from './githubConnectionProjection';

const owner = 'owner';
const target = {
  type: 'agent_service_access',
  id: 'agent-one',
  services: ['api-github', 'other'],
} as const;
const checked_at = '2026-01-01T00:00:00Z';
const root = 'https://identity.example/keys';
const first = {
  id: 'connection-a',
  label: 'First grant',
  state: 'revoked',
  source: 'personal',
  checked_at,
  account: { login: 'previous-login', account_key: 'same-account' },
  reported_scopes: ['repo'],
  observed_scopes: ['repo'],
  manage_url: `${root}/connection-a`,
};
const second = {
  ...first,
  id: 'connection-b',
  label: 'Second grant',
  state: 'active',
  account: { ...first.account, login: 'new-login' },
  manage_url: `${root}/connection-b`,
};
const facts = {
  target: { ...target, services: ['other', 'api-github'] },
  checked_at,
  inventory: { status: 'complete', connections: [first, second] },
  binding: {
    state: 'applied',
    applied_connection_id: first.id,
    scope_revision: 4,
    credential_generation: 7,
  },
  actions: {
    can_preview: true,
    can_approve_exact_connection: true,
    can_replace_retained_task_connection: false,
    manage_url: root,
  },
};
const wire = (ux_v1: unknown = facts) => ({ owner, ux_v1 });
const scope = {
  operation: 'public_repository_write',
  scope_status: 'satisfied',
  accepted_scope_sets: [['public_repo'], ['repo']],
  missing_capabilities: [],
  repository_status: 'not_checked',
  reference_status: 'not_checked',
  checked_at,
};

function deferredResponse() {
  let resolve!: (response: Response) => void;
  const promise = new Promise<Response>((complete) => {
    resolve = complete;
  });
  return { promise, resolve };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('uses only owner- and target-bound facts, with an explicit legacy fallback', () => {
  expect(parseGitHubConnectionReport(wire(), owner, target)).toMatchObject({
    kind: 'available',
    source: 'projection',
  });
  expect(parseGitHubConnectionReport(wire(), 'other-owner', target)).toEqual({
    kind: 'unavailable',
  });
  expect(
    parseGitHubConnectionReport(wire(), owner, { ...target, services: ['api-github'] }),
  ).toEqual({ kind: 'unavailable' });
  expect(
    parseGitHubConnectionReport(
      { owner, github: { manage_url: root, connections: [] } },
      owner,
      target,
    ),
  ).toMatchObject({
    kind: 'available',
    source: 'legacy',
    rows: [],
  });
  expect(
    parseGitHubConnectionReport(
      {
        ...wire({ ...facts, checked_at: 'invalid' }),
        github: { manage_url: root, connections: [] },
      },
      owner,
      target,
    ),
  ).toEqual({ kind: 'unavailable' });
});

it('uses delivered binding evidence and keeps separate grants from the same account', async () => {
  const select = vi.fn();
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json(wire())),
  );
  render(
    <GitHubConnectionCard
      owner={owner}
      target={target}
      currentId={second.id}
      selection={{ onSelect: select, onRefresh: vi.fn(), disabled: false }}
    />,
  );
  expect(await screen.findByText(/Current applied connection · First grant/)).toBeVisible();
  expect(screen.getByText('GitHub authorization was revoked')).toBeVisible();
  expect(screen.getByText(/Some connections share a GitHub account/)).toBeVisible();
  expect(screen.getByRole('radio', { name: /First grant/ })).toBeDisabled();
  expect(screen.getByRole('radio', { name: /Second grant/ })).not.toBeChecked();
  expect(select).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('radio', { name: /Second grant/ }));
  expect(select).toHaveBeenCalledExactlyOnceWith(second.id);
});

it.each(['unknown', 'applying', 'unselected'])(
  'shows server binding %s over the prior binding',
  async (state) => {
    const binding = { state, pending_connection_id: second.id };
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => Response.json(wire({ ...facts, binding }))),
    );
    render(<GitHubConnectionCard owner={owner} target={target} currentId={first.id} />);
    const message =
      state === 'unselected'
        ? 'No specific GitHub connection is selected.'
        : state === 'applying'
          ? /Approved, waiting to apply · Second grant/
          : 'The current GitHub connection could not be confirmed.';
    expect(await screen.findByRole('link', { name: /Second grant/ })).toBeVisible();
    expect(screen.getByText(message)).toBeVisible();
    expect(screen.queryByText(/Current applied connection/)).not.toBeInTheDocument();
    expect(screen.queryByRole('radio')).not.toBeInTheDocument();
  },
);

it.each(['unavailable', 'limit_exceeded'])(
  'shows %s without treating the inventory as empty',
  async (status) => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () =>
        Response.json(
          wire({
            ...facts,
            inventory: { status, connections: [] },
          }),
        ),
      ),
    );
    render(<GitHubConnectionCard owner={owner} target={target} />);
    const message = await screen.findByText(
      status === 'unavailable'
        ? /Connection details are unavailable/
        : /Too many GitHub connections/,
    );
    expect(message).toHaveAttribute('role', 'status');
    await screen.findByRole('link', { name: /Manage GitHub connections/ });
    expect(screen.queryByText(/No GitHub connections were found/)).not.toBeInTheDocument();
  },
);

it('suppresses cross-origin and mismatched exact management links', () => {
  const projected = {
    ...facts,
    inventory: {
      status: 'complete',
      connections: [
        { ...first, manage_url: 'https://other.example/keys/connection-a' },
        { ...second, manage_url: `${root}/connection-a` },
      ],
    },
  };
  const report = parseGitHubConnectionReport(wire(projected), owner, target);
  expect(report.kind === 'available' && report.rows.map(({ manage_url }) => manage_url)).toEqual([
    undefined,
    undefined,
  ]);
  const conflict = parseGitHubConnectionReport(
    {
      ...wire(projected),
      github: { manage_url: 'https://other.example/keys' },
    },
    owner,
    target,
  );
  expect(conflict).toMatchObject({ kind: 'available', manageUrl: undefined });
});

it('respects disabled capabilities even when a grant has both repo scope observations', async () => {
  const fetch = vi.fn(async () =>
    Response.json(
      wire({
        ...facts,
        actions: { ...facts.actions, can_preview: false, can_approve_exact_connection: false },
      }),
    ),
  );
  vi.stubGlobal('fetch', fetch);
  render(
    <GitHubConnectionCard
      owner={owner}
      target={target}
      operation="private_repository_read"
      selection={{ disabled: false, onSelect: vi.fn(), onRefresh: vi.fn() }}
    />,
  );
  expect(await screen.findByRole('radio', { name: /Second grant/ })).toBeDisabled();
  expect(screen.getAllByText('Exact connection approval is unavailable.')).toHaveLength(2);
  expect(screen.queryByRole('button', { name: /Check permissions/ })).not.toBeInTheDocument();
  expect(fetch).toHaveBeenCalledTimes(1);
});

it('rejects an assessment for a different operation on the selected grant', async () => {
  vi.stubGlobal(
    'fetch',
    vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(wire()))
      .mockResolvedValueOnce(
        Response.json(wire({ ...facts, assessment: { ...scope, connection_id: second.id } })),
      ),
  );
  render(
    <GitHubConnectionCard owner={owner} target={target} operation="private_repository_read" />,
  );
  fireEvent.click(await screen.findByRole('button', { name: /Check permissions · Second grant/ }));
  expect(
    await screen.findByText('GitHub permissions could not be checked for this connection.'),
  ).toBeVisible();
  expect(screen.queryByText('Required GitHub scopes verified.')).not.toBeInTheDocument();
});

it('checks an explicitly chosen grant and ignores a late assessment for another grant', async () => {
  const pending = deferredResponse();
  const requestBody = vi.fn();
  const responses = vi.fn<typeof fetch>(async (_url, options) => {
    requestBody(options?.body);
    if (
      options?.body ===
      JSON.stringify({ target, github_operation: scope.operation, github_connection_id: first.id })
    )
      return pending.promise;
    if (
      options?.body ===
      JSON.stringify({ target, github_operation: scope.operation, github_connection_id: second.id })
    )
      return Response.json(wire({ ...facts, assessment: { ...scope, connection_id: second.id } }));
    return Response.json(
      wire({
        ...facts,
        inventory: {
          status: 'complete',
          connections: [{ ...first, state: 'active' }, second],
        },
      }),
    );
  });
  vi.stubGlobal('fetch', responses);
  render(
    <GitHubConnectionCard owner={owner} target={target} operation="public_repository_write" />,
  );
  fireEvent.click(await screen.findByRole('button', { name: /Check permissions · First grant/ }));
  expect(screen.getByText('Checking GitHub permissions…')).toBeVisible();
  await waitFor(() => expect(requestBody).toHaveBeenCalledTimes(2));
  fireEvent.click(screen.getByRole('button', { name: /Check permissions · Second grant/ }));
  expect(await screen.findByText('Required GitHub scopes verified.')).toBeVisible();
  expect(screen.getByText('Accepted scopes · public_repo or repo')).toBeVisible();
  expect(screen.getByText('Repository access · Not checked')).toBeVisible();
  expect(screen.getByText('Ref access · Not checked')).toBeVisible();
  expect(screen.getByText(/Current applied connection · First grant/)).toBeVisible();
  await act(async () =>
    pending.resolve(
      Response.json(
        wire({
          ...facts,
          assessment: { ...scope, scope_status: 'insufficient', connection_id: first.id },
        }),
      ),
    ),
  );
  const secondRow = screen
    .getByRole('button', { name: /Check permissions · Second grant/ })
    .closest('li');
  expect(secondRow).not.toBeNull();
  if (!secondRow) throw new Error('missing second grant');
  expect(within(secondRow).getByText('Required GitHub scopes verified.')).toBeVisible();
  expect(screen.queryByText(/missing a required GitHub scope/)).not.toBeInTheDocument();
  expect(requestBody.mock.calls.map(([body]) => JSON.parse(String(body)))).toEqual([
    { target },
    { target, github_operation: scope.operation, github_connection_id: first.id },
    { target, github_operation: scope.operation, github_connection_id: second.id },
  ]);
});

it('discards an in-flight report when the owner or target changes', async () => {
  const pending = deferredResponse();
  const otherTarget: ConnectionTarget = { ...target, id: 'agent-two' };
  const fetchMock = vi
    .fn<typeof globalThis.fetch>()
    .mockImplementationOnce(() => pending.promise)
    .mockResolvedValueOnce(
      Response.json({
        owner: 'other-owner',
        ux_v1: {
          ...facts,
          target: otherTarget,
          inventory: { status: 'complete', connections: [] },
        },
      }),
    );
  vi.stubGlobal('fetch', fetchMock);
  const view = render(<GitHubConnectionCard owner={owner} target={target} />);
  await waitFor(() => expect(fetchMock).toHaveBeenCalledOnce());
  view.rerender(<GitHubConnectionCard owner="other-owner" target={otherTarget} />);
  expect(await screen.findByText(/No GitHub connections were found/)).toBeVisible();
  await act(async () => pending.resolve(Response.json(wire())));
  expect(screen.queryByText(/First grant/)).not.toBeInTheDocument();
});

it.each([403, 503])(
  'retries an unavailable GitHub projection after HTTP %i without republishing a stale grant',
  async (status) => {
    vi.useFakeTimers();
    vi.spyOn(Math, 'random').mockReturnValue(0);
    let finish!: (response: Response) => void;
    const fetch = vi
      .fn<typeof globalThis.fetch>()
      .mockResolvedValueOnce(Response.json(wire()))
      .mockResolvedValueOnce(Response.json({}, { status, headers: { 'Retry-After': '2' } }))
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finish = resolve;
          }),
      );
    vi.stubGlobal('fetch', fetch);
    const hook = renderHookWithQueryClient(() => useGithubConnectionReport(owner, target));

    expect(hook.result.current.report.kind).toBe('loading');
    await act(async () => {});
    expect(hook.result.current.report.kind).toBe('available');
    act(() => hook.result.current.refresh());
    await act(async () => {});
    expect(hook.result.current.report.kind).toBe('unavailable');
    act(() => hook.result.current.refresh());
    await act(async () => {});
    if (status === 503) {
      expect(fetch).toHaveBeenCalledTimes(2);
      await act(() => vi.advanceTimersByTimeAsync(2000));
    }
    expect(fetch).toHaveBeenCalledTimes(3);
    expect(hook.result.current.report.kind).not.toBe('available');
    const signal = fetch.mock.calls[2]?.[1]?.signal;
    hook.unmount();
    expect(signal?.aborted).toBe(true);
    await act(async () => finish(Response.json(wire())));
    expect(hook.result.current.report.kind).not.toBe('available');
  },
);
