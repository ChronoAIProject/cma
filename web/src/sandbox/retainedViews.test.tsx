import { act, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ApiError, createClient } from '@cma/client';
import { CmaClientProvider } from '../api/context';
import type { CmaWebClient } from '../api/client';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { WIRE_SANDBOX_DETAIL } from '../test/rest';
import { OwnerViewsProvider } from '../resources/retainedOwnerViews';
import { SandboxAccessPage } from '../resources/SandboxAccessPage';
import { SandboxPage } from './SandboxPage';
import { Console } from '../Console';
import type { AppRoute } from '../routing/routes';
import type { User } from '../auth/types';
import { AuthContextProvider } from '../auth/context';

function deferred<Value>() {
  let resolve!: (value: Value) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<Value>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}
const sandbox = { ...sandboxFixture(), owner: 'owner' };
const permissions = {
  createWorkspace: true,
  createAgent: true,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: true,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: true,
};
function fixture() {
  let detailStatus = 200;
  const grant = {
    capabilities: ['view_details'],
    owner: { kind: 'person' as const, is_current_person: true },
    revalidate_at: null,
    policy_revision: 1,
  };
  const access = vi.fn(
    async (): Promise<Omit<typeof grant, 'owner'> & { owner?: typeof grant.owner }> => ({
      capabilities: ['view_details'],
      revalidate_at: null,
      policy_revision: 1,
    }),
  );
  const shared = { value: false };
  const sdk = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) => {
      const path = new URL(String(input)).pathname;
      if (path.includes('/resource-access/')) return Response.json(await access());
      if (path.endsWith('/sandboxes/sbx_1')) {
        if (detailStatus !== 200)
          return Response.json({ detail: 'Private upstream message' }, { status: detailStatus });
        return Response.json({
          ...WIRE_SANDBOX_DETAIL,
          ...(shared.value ? { access: 'shared', name: 'Shared Sandbox', workspaces: [] } : {}),
          id: 'sbx_1',
          workspaces: (shared.value ? [] : WIRE_SANDBOX_DETAIL.workspaces).map((workspace) => ({
            ...workspace,
            sandbox_id: 'sbx_1',
          })),
        });
      }
      throw new Error(`Unexpected path ${path}`);
    },
  });
  const readSandbox = vi.fn(async () => sandbox);
  const client = agentClient({ resourceViews: sdk, readSandbox });
  const draw = (
    show: boolean,
    owner = 'owner',
    activeClient: CmaWebClient = client,
    id = 'sbx_1',
  ) => (
    <CmaClientProvider client={activeClient}>
      <OwnerViewsProvider viewerId={owner}>
        {show ? (
          <SandboxAccessPage
            key={id}
            client={activeClient.resourceViews}
            id={id}
            onNavigate={vi.fn()}
            personal={(accessUncertain, accessRetry) => (
              <SandboxPage
                client={activeClient}
                sandboxId={id}
                viewerId={owner}
                accessUncertain={accessUncertain}
                accessRetry={accessRetry}
                revision={0}
                permissions={permissions}
                busy={false}
                onAction={vi.fn()}
                onNavigate={vi.fn()}
              />
            )}
          />
        ) : (
          <p>Other page</p>
        )}
      </OwnerViewsProvider>
    </CmaClientProvider>
  );
  const authenticated = () => {
    access.mockResolvedValue(grant);
    return (
      <AuthContextProvider
        provider={{
          current: async () => ({
            status: 'authenticated',
            user: {
              id: 'owner',
              handle: 'Owner',
              visitor: false,
              capabilities: ['use_own_sandboxes'],
            },
          }),
          signIn: async () => {},
          signOut: async () => {},
        }}
      >
        {draw(true)}
      </AuthContextProvider>
    );
  };
  return {
    access,
    client,
    readSandbox,
    draw,
    shared,
    authenticated,
    failDetail: (status: number) => {
      detailStatus = status;
    },
  };
}

it.each([401, 403, 404, 410])(
  'withdraws visible owner details on detail HTTP %s despite a current owner proof',
  async (status) => {
    vi.useFakeTimers();
    try {
      const f = fixture();
      render(f.authenticated());
      await act(async () => {});
      expect(screen.getByRole('heading', { name: 'Atlas' })).toBeVisible();
      f.failDetail(status);
      await act(() => vi.advanceTimersByTimeAsync(60_001));
      expect(screen.queryByRole('heading', { name: 'Atlas' })).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Pause' })).not.toBeInTheDocument();
      expect(screen.queryByText('Private upstream message')).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  },
);

it('retains owner details under the independent proof and withdraws them when it expires', async () => {
  vi.useFakeTimers();
  try {
    const f = fixture();
    render(f.authenticated());
    await act(async () => {});
    expect(screen.getByRole('heading', { name: 'Atlas' })).toBeVisible();
    f.failDetail(503);
    await act(() => vi.advanceTimersByTimeAsync(60_001));
    expect(screen.getByRole('heading', { name: 'Atlas' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Pause' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Retry environment check' })).toBeEnabled();
    f.access.mockRejectedValue(new TypeError('network unavailable'));
    await act(() => vi.advanceTimersByTimeAsync(55_000));
    expect(screen.queryByRole('heading', { name: 'Atlas' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Pause' })).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it.each(['ownership', 'view capability'] as const)(
  'withdraws retained Sandbox details when the current proof revokes %s',
  async (revoked) => {
    vi.useFakeTimers();
    try {
      const f = fixture();
      render(f.authenticated());
      await act(async () => {});
      f.failDetail(503);
      await act(() => vi.advanceTimersByTimeAsync(60_001));
      expect(screen.getByRole('heading', { name: 'Atlas' })).toBeVisible();
      expect(screen.getByRole('button', { name: 'Pause' })).toBeDisabled();

      f.access.mockResolvedValue({
        capabilities: revoked === 'ownership' ? ['view_details'] : [],
        owner: { kind: 'person', is_current_person: revoked !== 'ownership' },
        revalidate_at: null,
        policy_revision: 2,
      });
      await act(() => vi.advanceTimersByTimeAsync(30_000));
      expect(screen.queryByRole('heading', { name: 'Atlas' })).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Pause' })).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  },
);

it('withholds cached owner details until access is checked and holds commands until detail is fresh', async () => {
  const f = fixture();
  const view = render(f.draw(true));
  await screen.findByText('Agent one');
  expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
  const nextAccess = deferred<Awaited<ReturnType<typeof f.access>>>();
  const nextSandbox = deferred<typeof sandbox>();
  f.access.mockImplementation(() => nextAccess.promise);
  f.readSandbox.mockImplementation(() => nextSandbox.promise);
  view.rerender(f.draw(false));
  view.rerender(f.draw(true));
  expect(screen.getByRole('heading', { name: 'Opening Sandbox' })).toBeInTheDocument();
  expect(screen.queryByRole('heading', { name: 'Atlas' })).not.toBeInTheDocument();
  expect(screen.queryByRole('link', { name: 'Agent one' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Pause' })).not.toBeInTheDocument();
  await act(async () =>
    nextAccess.resolve({ capabilities: ['view_details'], revalidate_at: null, policy_revision: 1 }),
  );
  expect(screen.getByRole('button', { name: 'Pause' })).toBeDisabled();
  await act(async () => nextSandbox.resolve({ ...sandbox, name: 'Fresh Sandbox' }));
  expect(screen.getByRole('heading', { name: 'Fresh Sandbox' })).toBeInTheDocument();
  await waitFor(() => expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled());
});

it('removes retained owner content on access refusal and does not restore it on another visit', async () => {
  const f = fixture();
  const view = render(f.draw(true));
  await screen.findByText('Agent one');
  const nextAccess = deferred<Awaited<ReturnType<typeof f.access>>>();
  f.access.mockImplementation(() => nextAccess.promise);
  f.readSandbox.mockImplementation(() => new Promise(() => {}));
  view.rerender(f.draw(false));
  view.rerender(f.draw(true));
  expect(screen.queryByText('Agent one')).not.toBeInTheDocument();
  await act(async () => nextAccess.reject(new ApiError(403, 'Access removed')));
  await screen.findByRole('heading', { name: 'Sandbox unavailable' });
  expect(screen.queryByText('Agent one')).not.toBeInTheDocument();
  f.access.mockImplementation(() => new Promise(() => {}));
  view.rerender(f.draw(false));
  view.rerender(f.draw(true));
  expect(screen.getByRole('heading', { name: 'Opening Sandbox' })).toBeInTheDocument();
  expect(screen.queryByText('Atlas')).not.toBeInTheDocument();
});

it.each(['owner', 'client', 'resource'] as const)(
  'does not reuse a Sandbox snapshot after a changed %s context',
  async (changed) => {
    const f = fixture();
    const view = render(f.draw(true));
    await screen.findByText('Agent one');
    f.access.mockImplementation(() => new Promise(() => {}));
    f.readSandbox.mockImplementation(() => new Promise(() => {}));
    view.rerender(f.draw(false));
    view.rerender(
      f.draw(
        true,
        changed === 'owner' ? 'other-owner' : 'owner',
        changed === 'client' ? { ...f.client } : f.client,
        changed === 'resource' ? 'sbx_other' : 'sbx_1',
      ),
    );
    expect(screen.getByRole('heading', { name: 'Opening Sandbox' })).toBeInTheDocument();
    expect(screen.queryByText('Atlas')).not.toBeInTheDocument();
    expect(screen.queryByText('Agent one')).not.toBeInTheDocument();
  },
);

it('discards a retired snapshot so revisits cannot revive its old active controls', async () => {
  const f = fixture();
  const view = render(f.draw(true));
  await screen.findByText('Agent one');
  f.readSandbox.mockResolvedValue({ ...sandbox, status: 'retired' });
  view.rerender(f.draw(false));
  view.rerender(f.draw(true));
  await screen.findByText(
    'This Sandbox has been deleted. Its runtime is gone; retained history remains read-only.',
  );
  f.access.mockImplementation(() => new Promise(() => {}));
  view.rerender(f.draw(false));
  view.rerender(f.draw(true));
  expect(screen.getByRole('heading', { name: 'Opening Sandbox' })).toBeInTheDocument();
});

it('replaces cached personal content with the shared projection and forgets the owner snapshot', async () => {
  const f = fixture();
  const view = render(f.draw(true));
  await screen.findByText('Agent one');
  f.shared.value = true;
  f.readSandbox.mockImplementation(() => new Promise(() => {}));
  view.rerender(f.draw(false));
  view.rerender(f.draw(true));
  await screen.findByRole('heading', { name: 'Shared Sandbox' });
  expect(screen.queryByText('Agent one')).not.toBeInTheDocument();
  expect(screen.queryByText('Agent access')).not.toBeInTheDocument();
  f.access.mockImplementation(() => new Promise(() => {}));
  view.rerender(f.draw(false));
  view.rerender(f.draw(true));
  expect(screen.getByRole('heading', { name: 'Opening Sandbox' })).toBeInTheDocument();
  expect(screen.queryByText('Atlas')).not.toBeInTheDocument();
});

it.each(['owner', 'client'] as const)(
  'restores retained children through Console wrappers and isolates a different %s',
  async (changed) => {
    const readSandbox = vi.fn(async () => sandbox);
    const base = agentClient();
    const readWorkspace = vi.fn(base.readWorkspace);
    const readAgent = vi.fn(base.readAgent);
    const readSandboxProfileSettings = vi.fn(base.readSandboxProfileSettings);
    const client = agentClient({
      listSandboxes: async () => ({ items: [] }),
      readSandbox,
      readWorkspace,
      readAgent,
      readSandboxProfileSettings,
    });
    const user: User = {
      id: 'owner',
      handle: 'Owner',
      visitor: false,
      capabilities: ['use_own_sandboxes'],
    };
    const route: AppRoute = { kind: 'sandbox', sandboxId: 'sbx_1' };
    const away: AppRoute = { kind: 'not_found', pathname: '/missing' };
    const draw = (activeRoute: AppRoute, activeClient = client, activeUser = user) => (
      <CmaClientProvider client={activeClient}>
        <Console user={activeUser} route={activeRoute} onNavigate={vi.fn()} onSignOut={vi.fn()} />
      </CmaClientProvider>
    );
    const view = render(draw(route));
    await screen.findByText('Agent one');
    expect(readWorkspace).toHaveBeenCalledTimes(1);
    expect(readAgent).toHaveBeenCalledTimes(1);
    expect(readSandboxProfileSettings).toHaveBeenCalledTimes(1);
    const pending = deferred<typeof sandbox>();
    readSandbox.mockImplementation(() => pending.promise);
    view.rerender(draw(away));
    view.rerender(draw(route));
    expect(screen.getByRole('heading', { name: 'Atlas' })).toBeInTheDocument();
    expect(screen.getByText('Agent one')).toBeInTheDocument();
    expect(screen.queryByLabelText('Loading Sandbox')).not.toBeInTheDocument();
    expect(screen.queryByText('Loading workspaces')).not.toBeInTheDocument();
    await act(async () => pending.resolve(structuredClone(sandbox)));
    expect(readWorkspace).toHaveBeenCalledTimes(1);
    expect(readAgent).toHaveBeenCalledTimes(1);
    expect(readSandboxProfileSettings).toHaveBeenCalledTimes(1);
    readSandbox.mockImplementation(() => new Promise(() => {}));
    view.rerender(draw(away));
    view.rerender(
      draw(
        route,
        changed === 'client' ? { ...client } : client,
        changed === 'owner' ? { ...user, id: 'other-owner' } : user,
      ),
    );
    expect(screen.queryByRole('heading', { name: 'Atlas' })).not.toBeInTheDocument();
    expect(screen.queryByText('Agent one')).not.toBeInTheDocument();
  },
);
