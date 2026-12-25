import { ApiError } from '@cma/client';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Console } from './Console';
import type { ConsoleProps } from './ConsoleTypes';
import { readAgentDraft, saveAgentDraft } from './agent/draftStorage';
import { CmaClientProvider } from './api/context';
import type { User } from './auth/types';
import { persistDeletion } from './deletionRecovery';
import { deferred } from './data/testing/deferred.test-support';
import type { AppRoute } from './routing/routes';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, AGENT_USAGE, agentClient } from './test/agent';
import { sandboxFixture, workspaceFixture } from './test/hierarchy';
import { renderAgentRoute } from './test/renderAgentRoute';
import { ToastRegion } from './ui/ToastRegion';

const user: User = {
  id: 'owner',
  handle: 'Owner',
  visitor: false,
  capabilities: ['use_own_sandboxes', 'delete_own_sandbox', 'create_sandbox'],
};
const currentAgent = AGENT_DETAIL.id;
const otherAgent = 'agt_other';
const openAgent: AppRoute = { kind: 'agent', agentId: currentAgent };

afterEach(() => {
  localStorage.clear();
  sessionStorage.clear();
});

async function setup(
  status: 'deleted' | 'working' | 'stopped' | 'ready' = 'stopped',
  otherReady = false,
  initial: AppRoute = openAgent,
  sandboxState: Partial<ReturnType<typeof sandboxFixture>> = {},
) {
  const receipt = deferred<void>();
  const original = workspaceFixture('stopped');
  const workspace = {
    ...original,
    agents: [
      { ...original.agents[0]!, status },
      { ...original.agents[0]!, id: otherAgent, title: 'Other Agent' },
    ],
  };
  const otherWorkspace = {
    ...original,
    id: 'wsp_other',
    name: 'Other directory',
    path: '/workspaces/other-directory',
    agents: [],
    worktrees: [],
  };
  const sandbox = {
    ...sandboxFixture(),
    owner: user.id,
    workspaceCount: 2,
    workspaces: [workspace, otherWorkspace],
    ...sandboxState,
  };
  const write = vi.fn(() => receipt.promise);
  const client = agentClient({
    listSandboxes: async () => ({ items: [sandbox] }),
    readSandbox: async () => sandbox,
    readWorkspace: async (id) => (id === otherWorkspace.id ? otherWorkspace : workspace),
    readAgentTranscript: async (agentId) => ({ ...AGENT_TRANSCRIPT, agentId }),
    readAgentUsage: async (agentId) => ({ ...AGENT_USAGE, agentId }),
    readAgent: async (id) => ({
      ...AGENT_DETAIL,
      id,
      title: id === currentAgent ? AGENT_DETAIL.title : 'Other Agent',
      status: id === currentAgent ? status : otherReady ? 'ready' : 'stopped',
      worktree: {
        ...AGENT_DETAIL.worktree,
        agentId: id,
        status: id === currentAgent && status === 'deleted' ? 'removed' : 'ready',
      },
    }),
    deleteAgent: write,
    deleteSandbox: write,
    removeWorkspace: write,
    stopAgent: vi.fn(async () => {
      status = 'stopped';
    }),
  });
  const navigate = vi.fn();
  const draw = (route: AppRoute = openAgent, props: Partial<ConsoleProps> = {}) => (
    <CmaClientProvider client={client}>
      <Console user={user} route={route} onNavigate={navigate} onSignOut={vi.fn()} {...props} />
    </CmaClientProvider>
  );
  const view = await renderAgentRoute(() => render(draw(initial)));
  return {
    navigate,
    write,
    receipt,
    client,
    view,
    draw,
    markDeleted: () => {
      status = 'deleted';
    },
  };
}

async function choose(row: string | RegExp, action: string, confirm: string) {
  fireEvent.click(await screen.findByRole('button', { name: row }));
  fireEvent.click(screen.getByRole('menuitem', { name: action }));
  const dialog = await screen.findByRole('dialog');
  fireEvent.click(within(dialog).getByRole('checkbox'));
  const button = within(dialog).getByRole('button', { name: confirm });
  await waitFor(() => expect(button).toBeEnabled());
  await act(async () => fireEvent.click(button));
}

const targets = ['Agent', 'Workspace', 'Sandbox', 'other Agent'] as const;
type Target = (typeof targets)[number];
type Setup = Awaited<ReturnType<typeof setup>>;

/** Each entry point starts the delete, then leaves Agent one open while it runs. */
const entryPoints: Record<string, (target: Target) => Promise<Setup>> = {
  sidebar: async (target) => {
    const run = await setup();
    if (target === 'Workspace' || target === 'Sandbox') {
      fireEvent.click(await screen.findByRole('button', { name: 'Environments' }));
      if (target === 'Workspace')
        fireEvent.click(screen.getByRole('button', { name: 'Expand Atlas' }));
    }
    if (target === 'Agent') await choose('Options for Agent one', 'Delete', 'Delete Agent');
    if (target === 'other Agent') await choose('Options for Other Agent', 'Delete', 'Delete Agent');
    if (target === 'Workspace')
      await choose(/^Options for .*chrono-bot/, 'Remove', 'Delete Workspace');
    if (target === 'Sandbox') await choose('Options for Atlas', 'Delete', 'Request deletion');
    return run;
  },
  // A header menu deletes the page it belongs to. The browser's Back key still works behind the
  // dialog, so a delete started on another page can finish while Agent one is open.
  header: async (target) => {
    const pages: Record<Target, AppRoute> = {
      Agent: openAgent,
      'other Agent': { kind: 'agent', agentId: otherAgent },
      Workspace: { kind: 'workspace', workspaceId: AGENT_DETAIL.workspace.id },
      Sandbox: { kind: 'sandbox', sandboxId: AGENT_DETAIL.sandbox.id },
    };
    const run = await setup('stopped', false, pages[target]);
    if (target === 'Workspace')
      await choose('More actions', 'Delete workspace', 'Delete Workspace');
    else if (target === 'Sandbox')
      await choose('More actions', 'Delete Sandbox', 'Request deletion');
    else await choose('More Agent actions', 'Delete task', 'Delete Agent');
    if (target !== 'Agent') await act(async () => run.view.rerender(run.draw()));
    return run;
  },
};

describe.each(Object.keys(entryPoints))('from the %s', (entry) => {
  it.each(targets)('leaves the open Agent only when deleting its %s removes it', async (target) => {
    const { navigate, receipt, write } = await entryPoints[entry]!(target);
    saveAgentDraft(user.id, currentAgent, { revision: 'one', content: 'Draft', attachments: [] });
    expect(write).toHaveBeenCalledOnce();
    expect(navigate).not.toHaveBeenCalled();
    await act(async () => receipt.resolve());
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    if (target === 'other Agent') {
      expect(navigate).not.toHaveBeenCalled();
      expect(screen.getByRole('heading', { name: AGENT_DETAIL.title })).toBeVisible();
      expect(readAgentDraft(user.id, currentAgent).content).toBe('Draft');
    } else {
      expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'home' }, { replace: true });
      expect(readAgentDraft(user.id, currentAgent).content).toBe('');
      expect(screen.getByRole('main')).toHaveFocus();
    }
  });

  it.each([
    ['another Agent', { kind: 'agent', agentId: otherAgent }, {}],
    ['another page', { kind: 'artifacts' }, {}],
    ['a page over the Agent', openAgent, { visible: false }],
  ] as const)('stays on %s opened while the delete runs', async (_page, route, props) => {
    const { navigate, receipt, view, draw } = await entryPoints[entry]!('Agent');
    await act(async () => view.rerender(draw(route, props)));
    await act(async () => receipt.resolve());
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(navigate).not.toHaveBeenCalled();
    if (route !== openAgent) await waitFor(() => expect(document.body).not.toHaveFocus());
  });

  it('leaves the next account and its draft alone when the delete finishes late', async () => {
    const { navigate, receipt, view, draw } = await entryPoints[entry]!('Agent');
    await act(async () => view.rerender(draw(openAgent, { user: { ...user, id: 'next-owner' } })));
    saveAgentDraft('next-owner', currentAgent, {
      revision: 'next',
      content: 'Draft of the next account',
      attachments: [],
    });
    await act(async () => receipt.resolve());
    expect(navigate).not.toHaveBeenCalled();
    expect(readAgentDraft('next-owner', currentAgent).content).toBe('Draft of the next account');
  });
});

describe('a delete recovered after a reload', () => {
  const unconfirmed = (agentId: string) => ({
    action: { kind: 'delete_agent' as const, agentId },
    key: 'unconfirmed-delete',
    accepted: false,
  });

  it.each([
    ['leaves the open Agent', currentAgent, 1],
    ['stays when another Agent was deleted', otherAgent, 0],
  ] as const)('%s once a retry is accepted', async (_name, agentId, visits) => {
    persistDeletion(user.id, unconfirmed(agentId));
    const { navigate, receipt, write } = await setup();
    const retry = await screen.findByRole('button', { name: 'Retry delete' });
    await waitFor(() => expect(retry).toBeEnabled());
    await act(async () => fireEvent.click(retry));
    expect(write).toHaveBeenCalledExactlyOnceWith(agentId, {
      idempotencyKey: 'unconfirmed-delete',
    });
    await act(async () => receipt.resolve());
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(navigate.mock.calls).toEqual(Array(visits).fill([{ kind: 'home' }, { replace: true }]));
  });

  it('leaves the open Agent after the owner reads that it was already deleted', async () => {
    persistDeletion(user.id, unconfirmed(currentAgent));
    const { navigate, write } = await setup('deleted');
    const dialog = await screen.findByRole('dialog', { name: 'Agent deleted' });
    expect(navigate).not.toHaveBeenCalled();
    await act(async () => fireEvent.click(within(dialog).getByRole('button', { name: 'Done' })));
    expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'home' }, { replace: true });
    expect(write).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.getByRole('main')).toHaveFocus());
  });

  const retiring = sandboxFixture('retiring');
  const stopped: typeof retiring = {
    ...retiring,
    lifecycle: {
      ...retiring.lifecycle!,
      result: {
        state: 'failed',
        code: 'retirement_retry_exhausted',
        continuing: false,
        actions: ['observe'],
      },
    },
  };
  // A Sandbox never returns from its retirement, so its Agent takes no input again even when the
  // cleanup has stopped.
  it.each([
    ['is still running', retiring, 'Deleting Sandbox', 'Deleting 1 environment'],
    ['has stopped', stopped, 'Sandbox deletion stopped', '1 deletion needs attention'],
  ] as const)(
    'leaves the open Agent when the cleanup of its Sandbox %s, and keeps the status in reach',
    async (_name, { status, lifecycle }, title, message) => {
      persistDeletion(user.id, {
        action: { kind: 'delete_sandbox', sandboxId: AGENT_DETAIL.sandbox.id },
        key: 'unconfirmed-delete',
        accepted: false,
      });
      const { navigate, write, view, draw } = await setup('stopped', false, openAgent, {
        status,
        lifecycle,
      });
      render(<ToastRegion />);
      saveAgentDraft(user.id, currentAgent, { revision: 'one', content: 'Draft', attachments: [] });
      const dialog = await screen.findByRole('dialog', { name: title });
      expect(navigate).not.toHaveBeenCalled();
      await act(async () =>
        fireEvent.click(within(dialog).getByText('Close', { selector: 'button' })),
      );
      expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'home' }, { replace: true });
      expect(readAgentDraft(user.id, currentAgent).content).toBe('');
      expect(write).not.toHaveBeenCalled();

      await act(async () => view.rerender(draw({ kind: 'home' })));
      const notice = await screen.findByRole('list', { name: 'Current notifications' });
      await waitFor(() => expect(notice).toHaveTextContent(message));
      fireEvent.click(within(notice).getByRole('button', { name: 'Deletion status' }));
      const progress = await screen.findByRole('dialog', { name: 'Deletion progress' });
      fireEvent.click(within(progress).getByRole('button', { name: /^View deletion status for/ }));
      expect(await screen.findByRole('dialog', { name: title })).toBeVisible();
    },
  );

  it('keeps the deleted Agent open after its accepted delete is only looked up', async () => {
    persistDeletion(user.id, { ...unconfirmed(currentAgent), accepted: true });
    const { navigate } = await setup('stopped');
    fireEvent.click(await screen.findByRole('button', { name: 'More Agent actions' }));
    fireEvent.click(screen.getByRole('menuitem', { name: 'View deletion status' }));
    const dialog = await screen.findByRole('dialog', { name: 'Deleting Agent' });
    await act(async () =>
      fireEvent.click(within(dialog).getByText('Close', { selector: 'button' })),
    );
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(navigate).not.toHaveBeenCalled();
  });
});

it('keeps a deleted bookmark on its read-only view', async () => {
  const { navigate, write } = await setup('deleted');
  expect(await screen.findByPlaceholderText('This Agent was deleted.')).toBeDisabled();
  expect(navigate).not.toHaveBeenCalled();
  expect(write).not.toHaveBeenCalled();
});

it('keeps the deleted view when another tab deletes an Agent with an unsent draft here', async () => {
  const { navigate, write, view, draw, markDeleted } = await setup('ready');
  fireEvent.change(await screen.findByRole('textbox', { name: 'Message' }), {
    target: { value: 'An unsent draft' },
  });
  markDeleted();
  view.unmount();
  await renderAgentRoute(() => render(draw()));
  expect(await screen.findByPlaceholderText('This Agent was deleted.')).toBeDisabled();
  expect(screen.queryByDisplayValue('An unsent draft')).not.toBeInTheDocument();
  expect(navigate).not.toHaveBeenCalled();
  expect(write).not.toHaveBeenCalled();
});

it('waits for the delete receipt after Stop and delete', async () => {
  const { navigate, write, receipt, client } = await setup('working');
  await choose('Options for Agent one', 'Delete', 'Stop and delete');
  expect(client.stopAgent).toHaveBeenCalledOnce();
  await waitFor(() => expect(write).toHaveBeenCalledOnce(), { timeout: 5000 });
  expect(navigate).not.toHaveBeenCalled();
  await act(async () => receipt.resolve());
  expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'home' }, { replace: true });
});

it('returns home when the successful local receipt arrives after cleanup was observed', async () => {
  const { navigate, receipt, markDeleted } = await setup();
  await choose('Options for Agent one', 'Delete', 'Delete Agent');
  markDeleted();
  await act(async () => document.dispatchEvent(new Event('visibilitychange')));
  await screen.findByRole('dialog', { name: 'Agent deleted' });
  expect(navigate).not.toHaveBeenCalled();
  await act(async () => receipt.resolve());
  expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'home' }, { replace: true });
});

it.each(['receipt first', 'cleanup first'] as const)(
  'preserves another draft when reopening the deleted Agent after %s',
  async (order) => {
    const { navigate, write, receipt, markDeleted, view, draw } = await setup('ready', true);
    const firstDraft = 'Unsent text for the deleted Agent';
    const secondDraft = 'Keep this newer draft in the other Agent';
    const otherRoute = { kind: 'agent', agentId: otherAgent } as const;
    fireEvent.change(await screen.findByRole('textbox', { name: 'Message' }), {
      target: { value: firstDraft },
    });
    expect(readAgentDraft(user.id, currentAgent).content).toBe(firstDraft);

    await choose('Options for Agent one', 'Delete', 'Stop and delete');
    await waitFor(() => expect(write).toHaveBeenCalledOnce(), { timeout: 5000 });
    if (order === 'cleanup first') {
      markDeleted();
      await act(async () => document.dispatchEvent(new Event('visibilitychange')));
      await screen.findByRole('dialog', { name: 'Agent deleted' });
      expect(navigate).not.toHaveBeenCalled();
    }
    await act(async () => receipt.resolve());
    expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'home' }, { replace: true });
    expect.soft(readAgentDraft(user.id, currentAgent).content).toBe('');
    view.rerender(draw({ kind: 'home' }));

    view.rerender(draw(otherRoute));
    const composer = await screen.findByRole('textbox', { name: 'Message' });
    await waitFor(() => expect(composer).toBeEnabled());
    fireEvent.change(composer, {
      target: { value: secondDraft },
    });
    view.unmount();
    const reloaded = await renderAgentRoute(() => render(draw(otherRoute)));
    expect(await screen.findByRole('textbox', { name: 'Message' })).toHaveValue(secondDraft);

    markDeleted();
    reloaded.rerender(draw());
    const deleted = await screen.findByPlaceholderText('This Agent was deleted.');
    expect(deleted).toBeDisabled();
    expect(deleted).toHaveValue('');
    reloaded.rerender(draw(otherRoute));
    const returned = await screen.findByRole('textbox', { name: 'Message' });
    expect.soft(returned).toHaveValue(secondDraft);
    expect(readAgentDraft(user.id, otherAgent).content).toBe(secondDraft);
  },
);

it.each([new ApiError(429, 'Retry later'), new Error('Response lost')])(
  'keeps the current URL after %s',
  async (failure) => {
    const { navigate, receipt, write } = await setup();
    await choose('Options for Agent one', 'Delete', 'Delete Agent');
    await act(async () => receipt.reject(failure));
    expect(write).toHaveBeenCalledOnce();
    expect(navigate).not.toHaveBeenCalled();
  },
);
