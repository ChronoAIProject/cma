import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { agentMascotAssets } from '../brand/agentMascotAssets';
import type { SandboxDetail } from '../api/types';
import type { TreePermissions } from '../shell/Tree';
import { agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { stubHorizontalStripLayout } from '../test/horizontalStrip';
import { SandboxPage } from './SandboxPage';
import { DocumentTitleScope, useDocumentTitle } from '../ui/useDocumentTitle';

const permissions: TreePermissions = {
  createWorkspace: true,
  createAgent: true,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: true,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: true,
};

afterEach(() => {
  window.history.replaceState(null, '', '/');
});

function page(
  readSandbox: () => Promise<SandboxDetail> = async () => sandboxFixture(),
  overrides: Parameters<typeof agentClient>[0] = {},
) {
  return render(
    <SandboxPage
      client={agentClient({ readSandbox, ...overrides })}
      sandboxId="sbx_1"
      revision={0}
      permissions={permissions}
      busy={false}
      onAction={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );
}

it('opens the tab the URL names and keeps the selection in the query', async () => {
  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=access');
  page();
  expect(await screen.findByRole('tab', { name: 'Access' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('heading', { name: 'Service access' })).toBeVisible();
  fireEvent.click(screen.getByRole('tab', { name: 'Workspaces' }));
  expect(window.location.search).toBe('?tab=workspaces');
  fireEvent.click(screen.getByRole('tab', { name: 'Overview' }));
  expect(window.location.pathname).toBe('/sandboxes/sbx_1');
  expect(window.location.search).toBe('');
});

it('opens Overview for an unknown tab and for a settled Sandbox without one', async () => {
  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=billing');
  page();
  expect(await screen.findByRole('tab', { name: 'Overview' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('heading', { name: 'Environment' })).toBeVisible();
});

it('shows the environment status poster across all four tabs', async () => {
  const { container } = page();
  const tab = await screen.findByRole('tab', { name: 'Overview' });
  const artwork = container.querySelector('[data-sandbox-alerts] .agent-mascot__artwork');
  expect(artwork?.querySelector('img')).toHaveAttribute(
    'src',
    agentMascotAssets.ready.light.posters[48],
  );
  expect(artwork).toHaveAttribute('aria-hidden', 'true');
  for (const name of ['Workspaces', 'Access', 'Activity']) {
    fireEvent.click(screen.getByRole('tab', { name }));
    expect(screen.getByRole('tab', { name })).toHaveAttribute('aria-selected', 'true');
    expect(container.querySelector('[data-sandbox-alerts] .agent-mascot__artwork')).toBe(artwork);
  }
  fireEvent.click(tab);
  expect(tab).toHaveAttribute('aria-selected', 'true');
});

it('opens a Sandbox that is still being prepared on its Activity', async () => {
  page(async () => ({ ...sandboxFixture('provisioning'), workspaces: [] }));
  expect(await screen.findByRole('tab', { name: 'Activity' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.queryByRole('button', { name: 'View progress' })).not.toBeInTheDocument();
});

it('offers the recorded progress of a state from its alert', async () => {
  page(async () => sandboxFixture('paused'));
  const alert = await screen.findByText(/Your work is preserved/);
  const progress = screen.getByRole('button', { name: 'View progress' });
  progress.focus();
  fireEvent.click(progress);
  expect(screen.getByRole('tab', { name: 'Activity' })).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByRole('tab', { name: 'Activity' })).toHaveFocus();
  expect(alert).toBeVisible();
  expect(screen.queryByRole('button', { name: 'View progress' })).not.toBeInTheDocument();
});

it('reports a failure once, as an error with the recorded remediation', async () => {
  page(async () => ({
    ...sandboxFixture('failed'),
    failure: { class: 'install_failed', detail: 'Install failed.', remediation: 'Retry later.' },
  }));
  const alert = await screen.findByRole('alert');
  expect(alert).toHaveTextContent('Your sandbox needs attention.');
  expect(alert).toHaveTextContent('Retry later.');
  expect(screen.queryByText(/Review the recorded failure/)).not.toBeInTheDocument();
});

it('lists each Workspace with its path, Agents and a creation action of its own', async () => {
  page();
  fireEvent.click(await screen.findByRole('tab', { name: 'Workspaces' }));
  const table = await screen.findByRole('table');
  const [header, row] = within(table).getAllByRole('row');
  expect(
    within(header!)
      .getAllByRole('columnheader')
      .map((cell) => cell.textContent),
  ).toEqual(['Workspace', 'Path', 'Agents', 'Actions']);
  expect(within(row!).getByRole('link', { name: 'chrono-bot' })).toHaveAttribute(
    'href',
    '/workspaces/wsp_1',
  );
  expect(within(row!).getByText('/workspaces/chrono-bot')).toBeInTheDocument();
  expect(within(row!).getByRole('link', { name: 'Agent one' })).toHaveAttribute(
    'href',
    '/agents/agt_1',
  );
  expect(await within(row!).findByText('gpt-5')).toBeInTheDocument();
  expect(within(row!).getByRole('button', { name: 'New agent in chrono-bot' })).toBeEnabled();
});

it('holds New agent here for a Workspace that is not ready', async () => {
  page(
    async () => ({
      ...sandboxFixture(),
      workspaces: [{ ...workspaceFixture(), status: 'preparing' }],
    }),
    { readWorkspace: async () => ({ ...workspaceFixture(), status: 'preparing' }) },
  );
  fireEvent.click(await screen.findByRole('tab', { name: 'Workspaces' }));
  const button = await screen.findByRole('button', { name: 'New agent in chrono-bot' });
  expect(button).toBeDisabled();
  expect(button).toHaveAccessibleDescription('The Workspace is not ready.');
});

it('reveals the selected Activity tab on ?tab=activity deep link and View progress at narrow widths', async () => {
  const layout = stubHorizontalStripLayout({
    containerSelector: '.sandbox-tabs__list',
    left: 16,
    clientWidth: 333,
    itemWidths: {
      Overview: 95,
      Workspaces: 112,
      Access: 80,
      Activity: 85,
    },
  });
  try {
    window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=activity');
    const first = page(async () => sandboxFixture('paused'));
    const deepLinkedActivity = await screen.findByRole('tab', { name: 'Activity' });
    const deepLinkedList = screen.getByRole('tablist', { name: 'Sandbox sections' });
    expect(deepLinkedActivity).toHaveAttribute('aria-selected', 'true');
    expect(deepLinkedList.scrollLeft).toBe(39);
    expect(deepLinkedActivity.getBoundingClientRect().right).toBeLessThanOrEqual(
      deepLinkedList.getBoundingClientRect().right,
    );
    first.unmount();

    // Start on Overview of a paused Sandbox, click View progress, return, and repeat.
    window.history.replaceState(null, '', '/sandboxes/sbx_1');
    page(async () => sandboxFixture('paused'));
    const overview = await screen.findByRole('tab', { name: 'Overview' });
    const list = screen.getByRole('tablist', { name: 'Sandbox sections' });
    const activity = screen.getByRole('tab', { name: 'Activity' });
    expect(list.scrollLeft).toBe(0);

    fireEvent.click(screen.getByRole('button', { name: 'View progress' }));
    expect(window.location.search).toBe('?tab=activity');
    expect(activity).toHaveAttribute('aria-selected', 'true');
    expect(list.scrollLeft).toBe(39);
    expect(activity.getBoundingClientRect().right).toBeLessThanOrEqual(
      list.getBoundingClientRect().right,
    );

    fireEvent.click(overview);
    expect(list.scrollLeft).toBe(0);

    fireEvent.click(screen.getByRole('button', { name: 'View progress' }));
    expect(list.scrollLeft).toBe(39);
    expect(activity.getBoundingClientRect().right).toBeLessThanOrEqual(
      list.getBoundingClientRect().right,
    );
  } finally {
    layout.restore();
  }
});

it('uses the Sandbox name in the document title across sections', async () => {
  page();
  await screen.findByRole('heading', { level: 1, name: 'Atlas' });
  expect(document.title).toBe('Atlas · CMA');
  fireEvent.click(screen.getByRole('tab', { name: 'Access' }));
  expect(document.title).toBe('Atlas · CMA');
});

it.each([true, false])(
  'refresh only repairs focus lost when View progress disappears (%s)',
  async (focused) => {
    const readSandbox = vi
      .fn<() => Promise<SandboxDetail>>()
      .mockResolvedValueOnce(sandboxFixture('reviving'))
      .mockResolvedValue(sandboxFixture());
    page(readSandbox);
    const progress = await screen.findByRole('button', { name: 'View progress' });
    const workspaces = screen.getByRole('tab', { name: 'Workspaces' });
    (focused ? progress : workspaces).focus();

    await act(async () => fireEvent(document, new Event('visibilitychange')));
    expect(progress).not.toBeInTheDocument();
    expect(focused ? screen.getByRole('heading', { level: 1 }) : workspaces).toHaveFocus();
    expect(screen.getByRole('tab', { name: 'Overview' })).toHaveAttribute('aria-selected', 'true');
  },
);

it('a retained hidden service cannot overwrite the current Sandbox title', async () => {
  function OtherService() {
    useDocumentTitle('Other resource', 'task');
    return null;
  }
  const client = agentClient();
  const tree = (sandboxVisible: boolean) => (
    <>
      <DocumentTitleScope visible={sandboxVisible}>
        <SandboxPage
          client={client}
          sandboxId="sbx_1"
          revision={0}
          permissions={permissions}
          busy={false}
          onAction={vi.fn()}
          onNavigate={vi.fn()}
        />
      </DocumentTitleScope>
      <DocumentTitleScope visible={!sandboxVisible}>
        <OtherService />
      </DocumentTitleScope>
    </>
  );
  const view = render(tree(true));
  await screen.findByRole('heading', { level: 1, name: 'Atlas' });
  expect(document.title).toBe('Atlas · CMA');
  view.rerender(tree(false));
  expect(document.title).toBe('Other resource · CMA');
  view.rerender(tree(true));
  expect(document.title).toBe('Atlas · CMA');
});
