import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { agentMascotAssets } from '../brand/agentMascotAssets';
import type { SandboxDetail } from '../api/types';
import type { TreePermissions } from '../shell/Tree';
import { agentClient } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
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

it('uses the same header and scroller while the initial detail is pending', async () => {
  let resolveDetail: (detail: SandboxDetail) => void = () => {};
  page(() => new Promise((resolve) => (resolveDetail = resolve)));
  const heading = screen.getByRole('heading', { name: 'Sandbox' });
  const scroller = heading.closest('.sandbox-page');
  expect(scroller).toHaveAttribute('aria-busy', 'true');
  expect(screen.getByRole('button', { name: 'Try again' })).toBeDisabled();
  await act(async () => {});
  await act(async () => resolveDetail(sandboxFixture()));
  expect(screen.getByRole('heading', { name: 'Atlas' })).toBe(heading);
  expect(heading.closest('.sandbox-page')).toBe(scroller);
  expect(scroller).not.toHaveAttribute('aria-busy');
});

it('opens the tab the URL names and keeps the selection in the query', async () => {
  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=access');
  page();
  expect(await screen.findByRole('tab', { name: 'Tools & Skills' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('heading', { name: 'Authorized tools' })).toBeVisible();
  fireEvent.click(screen.getByRole('tab', { name: 'Machine' }));
  expect(window.location.search).toBe('?tab=machine');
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
  expect(screen.getByRole('heading', { name: 'Tasks' })).toBeVisible();
});

it('shows the environment status poster across all three tabs', async () => {
  const { container } = page();
  const tab = await screen.findByRole('tab', { name: 'Overview' });
  const artwork = container.querySelector('[data-sandbox-alerts] .agent-mascot__artwork');
  expect(artwork?.querySelector('img')).toHaveAttribute(
    'src',
    agentMascotAssets.ready.light.posters[48],
  );
  expect(artwork).toHaveAttribute('aria-hidden', 'true');
  for (const name of ['Tools & Skills', 'Machine']) {
    fireEvent.click(screen.getByRole('tab', { name }));
    expect(screen.getByRole('tab', { name })).toHaveAttribute('aria-selected', 'true');
    expect(container.querySelector('[data-sandbox-alerts] .agent-mascot__artwork')).toBe(artwork);
  }
  fireEvent.click(tab);
  expect(tab).toHaveAttribute('aria-selected', 'true');
});

it('opens a Sandbox that is still being prepared on Overview with progress', async () => {
  page(async () => ({ ...sandboxFixture('provisioning'), workspaces: [] }));
  expect(await screen.findByRole('tab', { name: 'Overview' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('region', { name: 'Sandbox progress' })).toBeVisible();
});

it('offers the recorded progress of a state from its alert', async () => {
  page(async () => sandboxFixture('paused'));
  const alert = await screen.findByText(/Your work is preserved/);
  const progress = screen.getByRole('button', { name: 'View progress' });
  progress.focus();
  fireEvent.click(progress);
  expect(screen.getByRole('tab', { name: 'Overview' })).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByText('Paused', { selector: '#progress' })).toHaveFocus();
  expect(alert).toBeVisible();
  expect(screen.getByRole('region', { name: 'Sandbox progress' })).toBeVisible();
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

it('lists each Workspace with its path, source and a creation action of its own', async () => {
  page();
  fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
  const table = await screen.findByRole('table');
  const [header, row] = within(table).getAllByRole('row');
  expect(
    within(header!)
      .getAllByRole('columnheader')
      .map((cell) => cell.textContent),
  ).toEqual(['Workspace', 'Path', 'Source', 'Actions']);
  expect(within(row!).getByRole('link', { name: 'chrono-bot' })).toHaveAttribute(
    'href',
    '/workspaces/wsp_1',
  );
  expect(within(row!).getByText('/workspaces/chrono-bot')).toBeInTheDocument();
  expect(within(row!).getByText('https://example.test/chrono-bot.git')).toBeVisible();
  fireEvent.click(screen.getByRole('tab', { name: 'Overview' }));
  expect(await screen.findByRole('link', { name: 'Agent one' })).toHaveAttribute(
    'href',
    '/agents/agt_1',
  );
  fireEvent.click(screen.getByRole('tab', { name: 'Machine' }));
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
  fireEvent.click(await screen.findByRole('tab', { name: 'Machine' }));
  const button = await screen.findByRole('button', { name: 'New agent in chrono-bot' });
  expect(button).toBeDisabled();
  expect(button).toHaveAccessibleDescription('The Workspace is not ready.');
});

it('normalizes legacy Activity and Workspaces links and focuses their destination', async () => {
  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=activity');
  const first = page();
  const summary = await screen.findByText('Progress and history');
  expect(summary).toHaveFocus();
  expect(summary.parentElement).toHaveAttribute('open');
  expect(window.location.hash).toBe('#progress');
  expect(window.location.search).toBe('');
  first.unmount();

  window.history.replaceState(null, '', '/sandboxes/sbx_1?tab=workspaces');
  page();
  expect(await screen.findByRole('tab', { name: 'Machine' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  expect(screen.getByRole('heading', { name: 'Workspaces' })).toHaveFocus();
  expect(window.location.search).toBe('?tab=machine');
  expect(window.location.hash).toBe('#workspaces');
});

it('uses the Sandbox name in the document title across sections', async () => {
  page();
  await screen.findByRole('heading', { level: 1, name: 'Atlas' });
  expect(document.title).toBe('Atlas · CMA');
  fireEvent.click(screen.getByRole('tab', { name: 'Tools & Skills' }));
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
    const workspaces = screen.getByRole('tab', { name: 'Machine' });
    (focused ? progress : workspaces).focus();

    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    act(() => fireEvent(document, new Event('visibilitychange', { bubbles: true })));
    hidden.mockReturnValue(false);
    await act(async () => fireEvent(document, new Event('visibilitychange', { bubbles: true })));
    hidden.mockRestore();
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
