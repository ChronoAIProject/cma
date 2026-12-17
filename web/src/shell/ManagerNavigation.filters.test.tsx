import { useState } from 'react';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { ManagerNavigation } from './ManagerNavigation';
import { navigationFixture } from '../test/hierarchy';
import { chooseOption, expandNavigationFilters, openedOptions } from '../test/select';

const items = ['provisioning', 'pausing', 'retiring', 'retired'].map((status) => {
  const item = navigationFixture()[0]!;
  return {
    ...item,
    sandbox: {
      ...item.sandbox,
      id: status === 'retiring' ? 'sbx_cleanup_1' : status,
      name: `${status} fixture`,
      status: status as typeof item.sandbox.status,
    },
    workspaces: [],
  };
});
const props = {
  scope: '',
  route: { kind: 'agent_manager' } as const,
  viewerId: 'filter-viewer',
  permissions: {
    createWorkspace: false,
    createAgent: false,
    pauseSandbox: false,
    deleteSandbox: false,
    removeWorkspace: false,
    stopAgent: false,
    deleteAgent: false,
    exportHistory: false,
  },
  pending: false,
  busySandboxIds: new Set<string>(),
  deletingSandboxIds: new Set<string>(),
  onScope: vi.fn(),
  onViewDeletion: vi.fn(),
  onNavigate: vi.fn(),
  onAction: vi.fn(),
  navigation: { status: 'ready' as const, items, refresh: vi.fn(), refreshFromEvent: vi.fn() },
};
async function environments(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole('button', { name: 'Environments' }));
  await expandNavigationFilters(user);
}
afterEach(() => vi.restoreAllMocks());

it.each([true, false])(
  'returns from Shared to Tasks with the selected status filter (pointer focus=%s)',
  async (pointerFocus) => {
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async () => Response.json({ items: [] }),
    });
    function Host() {
      const [scope, setScope] = useState('shared');
      return (
        <ManagerNavigation
          {...props}
          viewerId="shared-return"
          client={client}
          scope={scope}
          onScope={setScope}
        />
      );
    }
    const user = userEvent.setup();
    render(<Host />);
    await expandNavigationFilters(user);
    await chooseOption(user, 'Agent status filter', /^Failed$/);
    expect(await screen.findByText('No matching tasks')).toBeVisible();
    const personal = screen.getByRole('button', { name: 'Back to Personal' });
    if (pointerFocus) {
      await user.click(personal);
    } else {
      expect(personal).not.toHaveFocus();
      await act(async () => fireEvent.click(personal));
    }
    expect(screen.getByRole('button', { name: 'Tasks' })).toHaveFocus();
    expect(screen.queryByRole('button', { name: 'Back to Personal' })).not.toBeInTheDocument();
    await expandNavigationFilters(user);
    expect(screen.getByRole('button', { name: 'Agent status filter' })).toHaveTextContent('Failed');
  },
);

it.each([
  ['shared', 'Shared', 'true', null],
  ['organization:org_research', 'Research (Organization)', 'false', 'org_research'],
] as const)(
  'keeps Personal pause filters local and recovers a saved Pausing filter in %s',
  async (scope, scopeLabel, shared, organization) => {
    const queries: URLSearchParams[] = [];
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async (input) => {
        const url = new URL(String(input));
        if (url.pathname === '/api/v1/organizations')
          return Response.json({
            items: [{ id: 'org_research', role: 'viewer', display_name: 'Research' }],
          });
        expect(url.pathname).toBe('/api/v1/agents/provenance');
        queries.push(url.searchParams);
        return Response.json({ items: [] });
      },
    });
    sessionStorage.setItem(
      `cma:navigation-filters:v1:${JSON.stringify([location.origin, props.viewerId, scope])}`,
      JSON.stringify({ agent: 'pausing', sandbox: 'all' }),
    );
    const pauseItems = [...navigationFixture('pausing'), ...navigationFixture('paused')];
    const navigation = { ...props.navigation, items: [pauseItems[0]!] };
    function Host({ paused = false }: { readonly paused?: boolean }) {
      const [activeScope, setActiveScope] = useState('');
      return (
        <ManagerNavigation
          {...props}
          client={client}
          scope={activeScope}
          onScope={setActiveScope}
          navigation={paused ? { ...navigation, items: [pauseItems[1]!] } : navigation}
        />
      );
    }

    const view = render(<Host />);
    const user = userEvent.setup();
    await expandNavigationFilters(user);
    const filter = 'Agent status filter';
    await chooseOption(user, filter, /^Pausing$/);
    expect(screen.getByRole('treeitem', { name: /Pausing/ })).toBeVisible();
    await chooseOption(user, filter, /^Paused$/);
    expect(screen.queryByRole('treeitem', { name: /Pausing/ })).not.toBeInTheDocument();
    view.rerender(<Host paused />);
    expect(screen.getByRole('treeitem', { name: /Paused/ })).toBeVisible();
    await chooseOption(user, filter, /^Pausing$/);

    await chooseOption(user, 'Navigation scope', scopeLabel);
    expect(screen.getByRole('button', { name: filter })).toHaveTextContent('All statuses');
    await screen.findByText(shared === 'true' ? 'No shared tasks' : 'No tasks');
    expect(queries).toHaveLength(1);
    expect(queries[0]?.get('task_status')).toBeNull();
    expect(queries[0]?.get('shared')).toBe(shared);
    expect(queries[0]?.get('organization')).toBe(organization);
    expect(await openedOptions(user, filter)).toEqual([
      'All statuses',
      'Ready to start',
      'Turn ended',
      'Working',
      'Waiting for approval',
      'Preparing',
      'Stopping',
      'Restarting',
      'Deleting',
      'Paused',
      'Stopped',
      'Failed',
      'Status unavailable',
    ]);
    await user.click(screen.getByRole('option', { name: /^Paused$/ }));
    await waitFor(() => expect(queries.at(-1)?.get('task_status')).toBe('paused'));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();

    await chooseOption(user, 'Navigation scope', 'Personal');
    expect(screen.getByRole('button', { name: filter })).toHaveTextContent('Pausing');
    view.rerender(<Host />);
    expect(screen.getByRole('treeitem', { name: /Pausing/ })).toBeVisible();
    await chooseOption(user, 'Navigation scope', scopeLabel);
    expect(screen.getByRole('button', { name: filter })).toHaveTextContent('Paused');
    await waitFor(() => expect(queries).toHaveLength(3));
    expect(queries.at(-1)?.get('task_status')).toBe('paused');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  },
);

it.each([
  ['Provisioning', 'Starting'],
  ['Pausing', 'Pausing'],
])(
  'aligns %s rows, count and empty state without changing deletion progress',
  async (label, rowStatus) => {
    const callbacks = { onAction: vi.fn(), onNavigate: vi.fn() };
    const view = render(<ManagerNavigation {...props} {...callbacks} />);
    const user = userEvent.setup();
    await environments(user);
    await chooseOption(user, 'Sandbox status filter', label);
    expect(screen.getByRole('button', { name: 'Filter' })).toHaveAccessibleDescription(label);
    const group = screen.getByRole('region', { name: `${label} sandboxes` });
    expect(group.querySelector('.resource-tree__count')).toHaveTextContent('1');
    expect(within(group).getAllByRole('treeitem')).toHaveLength(1);
    expect(within(group).getByRole('treeitem')).toHaveTextContent(`${label.toLowerCase()} fixture`);
    expect(within(group).getByRole('treeitem').querySelector('.tree-row__state')).toHaveTextContent(
      rowStatus,
    );
    const tree = within(group.closest<HTMLElement>('.manager-navigation')!);
    const footer = tree.getByText('Cleaning up 1 sandbox');
    expect(footer.closest('.manager-navigation__list')).toBeNull();
    await user.click(footer);
    expect(tree.getByRole('button', { name: 'View status for retiring fixture' })).toBeVisible();
    expect(screen.queryByText('retired fixture')).not.toBeInTheDocument();
    view.rerender(
      <ManagerNavigation
        {...props}
        {...callbacks}
        navigation={{
          ...props.navigation,
          items: items.filter((item) => item.sandbox.status !== label.toLowerCase()),
        }}
      />,
    );
    expect(screen.queryByRole('region', { name: `${label} sandboxes` })).not.toBeInTheDocument();
    expect(screen.getByText(`No Sandboxes match ${label}.`)).toBeVisible();
    expect(screen.queryByText('No Sandboxes')).not.toBeInTheDocument();
    expect(callbacks.onAction).not.toHaveBeenCalled();
    expect(callbacks.onNavigate).not.toHaveBeenCalled();
  },
);

it('restores each view after returning, remounting and clearing without opening environments automatically', async () => {
  const user = userEvent.setup();
  let view = render(<ManagerNavigation {...props} />);
  await expandNavigationFilters(user);
  await chooseOption(user, 'Agent status filter', 'Working');
  await environments(user);
  await chooseOption(user, 'Sandbox status filter', 'Pausing');
  await user.click(screen.getByRole('button', { name: 'Tasks' }));
  expect(screen.getByRole('button', { name: 'Agent status filter' })).toHaveTextContent('Working');
  await environments(user);
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'Pausing',
  );
  view.unmount();
  view = render(<ManagerNavigation {...props} />);
  expect(screen.getByRole('button', { name: 'Tasks' })).toHaveAttribute('aria-pressed', 'true');
  await expandNavigationFilters(user);
  expect(screen.getByRole('button', { name: 'Agent status filter' })).toHaveTextContent('Working');
  await environments(user);
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'Pausing',
  );
  await user.click(screen.getByRole('button', { name: 'Clear filters' }));
  view.unmount();
  render(<ManagerNavigation {...props} />);
  await expandNavigationFilters(user);
  expect(screen.getByRole('button', { name: 'Agent status filter' })).toHaveTextContent(
    'All statuses',
  );
  await environments(user);
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'All statuses',
  );
});

it('keeps scope and viewer filters separate and resets the environment view on a viewer change', async () => {
  const user = userEvent.setup();
  const client = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: async (input) =>
      Response.json({
        items: new URL(String(input)).pathname.endsWith('/organizations')
          ? [{ id: 'org_research', role: 'viewer', display_name: 'Research' }]
          : [],
      }),
  });
  const view = render(<ManagerNavigation {...props} client={client} />);
  await environments(user);
  await chooseOption(user, 'Sandbox status filter', 'Pausing');
  await chooseOption(user, 'Navigation scope', 'Shared');
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'All statuses',
  );
  await chooseOption(user, 'Sandbox status filter', 'Provisioning');
  await chooseOption(user, 'Navigation scope', 'Research (Organization)');
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'All statuses',
  );
  await chooseOption(user, 'Navigation scope', 'Shared');
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'Provisioning',
  );
  await user.click(screen.getByRole('button', { name: 'Tasks' }));
  await environments(user);
  expect(screen.getByRole('button', { name: 'Navigation scope' })).toHaveTextContent('Shared');
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'Provisioning',
  );
  await chooseOption(user, 'Navigation scope', 'Personal');
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'Pausing',
  );
  await chooseOption(user, 'Navigation scope', 'Shared');
  view.rerender(<ManagerNavigation {...props} client={client} viewerId="another-viewer" />);
  expect(screen.getByRole('button', { name: 'Tasks' })).toHaveAttribute('aria-pressed', 'true');
  await environments(user);
  expect(screen.getByRole('button', { name: 'Navigation scope' })).toHaveTextContent('Personal');
  expect(screen.getByRole('button', { name: 'Sandbox status filter' })).toHaveTextContent(
    'All statuses',
  );
});

it('shows a storage failure notice and still filters immediately', async () => {
  vi.spyOn(Object.getPrototypeOf(window.sessionStorage) as Storage, 'setItem').mockImplementation(
    () => {
      throw new Error('Quota');
    },
  );
  render(<ManagerNavigation {...props} />);
  const user = userEvent.setup();
  await environments(user);
  await chooseOption(user, 'Sandbox status filter', 'Pausing');
  expect(screen.getByRole('status')).toHaveTextContent(
    'Filters apply now but cannot be remembered after refresh.',
  );
  expect(
    screen.getByRole('tree', { name: 'Pausing sandboxes' }).querySelectorAll('[role="treeitem"]'),
  ).toHaveLength(1);
});

it('discards a late shared inventory response from the previous viewer', async () => {
  let complete!: (value: Response) => void;
  const firstClient = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: vi.fn((input) =>
      new URL(String(input)).pathname === '/api/v1/sandboxes'
        ? new Promise<Response>((resolve) => {
            complete = resolve;
          })
        : Promise.resolve(Response.json({ items: [] })),
    ),
  });
  const secondClient = createClient({
    baseUrl: 'https://fixture.invalid',
    fetch: vi.fn(async () => Response.json({ items: [] })),
  });
  const view = render(<ManagerNavigation {...props} client={firstClient} scope="shared" />);
  const user = userEvent.setup();
  await environments(user);
  await chooseOption(user, 'Navigation scope', 'Shared');
  const finish = complete;
  view.rerender(
    <ManagerNavigation {...props} viewerId="another-viewer" client={secondClient} scope="shared" />,
  );
  await environments(user);
  expect(screen.getByRole('button', { name: 'Navigation scope' })).toHaveTextContent('Personal');
  await chooseOption(user, 'Navigation scope', 'Shared');
  await screen.findByText(/No shared Sandboxes on this page/);
  await act(async () =>
    finish(
      Response.json({
        items: [
          {
            access: 'shared',
            created_at: '2026-11-01T00:00:00Z',
            updated_at: '2026-11-01T00:00:00Z',
            last_activity_at: '2026-11-01T00:00:00Z',
            id: 'sbx_old',
            name: 'Previous viewer resource',
            status: 'pausing',
            agent_count: 0,
            workspace_count: 0,
            worktree_count: 0,
          },
        ],
      }),
    ),
  );
  expect(screen.queryByText('Previous viewer resource')).not.toBeInTheDocument();
  expect(screen.getByText(/No shared Sandboxes on this page/)).toBeVisible();
});

it.each(['{Enter}', ' '])(
  'keeps keyboard focus inside the open Environments filter panel when Clear filters is activated with %j',
  async (key) => {
    const client = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async () => Response.json({ items: [] }),
    });
    const user = userEvent.setup();
    render(<ManagerNavigation {...props} client={client} />);
    await environments(user);
    await chooseOption(user, 'Navigation scope', 'Shared');
    await chooseOption(user, 'Sandbox status filter', 'Paused');

    const statusPicker = screen.getByRole('button', { name: 'Sandbox status filter' });
    const clear = screen.getByRole('button', { name: 'Clear filters' });
    await waitFor(() => expect(statusPicker).toHaveFocus());
    await user.tab();
    expect(clear).toHaveFocus();

    await user.keyboard(key);

    expect(screen.queryByRole('button', { name: 'Clear filters' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Environments' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByRole('button', { name: 'Filter' })).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('group', { name: 'Navigation filters' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Navigation scope' })).toHaveTextContent('Personal');
    expect(statusPicker).toHaveTextContent('All statuses');
    expect(document.activeElement).not.toBe(document.body);
    await waitFor(() => expect(statusPicker).toHaveFocus());
  },
);

it('keeps keyboard focus on the Tasks status filter when Clear filters unmounts via Space', async () => {
  const user = userEvent.setup();
  render(<ManagerNavigation {...props} />);
  await expandNavigationFilters(user);
  await chooseOption(user, 'Agent status filter', 'Working');

  const statusPicker = screen.getByRole('button', { name: 'Agent status filter' });
  const clear = screen.getByRole('button', { name: 'Clear filters' });
  await waitFor(() => expect(statusPicker).toHaveFocus());
  await user.tab();
  expect(clear).toHaveFocus();

  await user.keyboard(' ');

  expect(screen.queryByRole('button', { name: 'Clear filters' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Tasks' })).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByRole('button', { name: 'Filter' })).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByRole('group', { name: 'Navigation filters' })).toBeVisible();
  expect(statusPicker).toHaveTextContent('All statuses');
  expect(document.activeElement).not.toBe(document.body);
  await waitFor(() => expect(statusPicker).toHaveFocus());
});
