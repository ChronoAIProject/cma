import { ApiError } from '@cma/client';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { Console } from './Console';
import { readAgentDraft } from './agent/draftStorage';
import { CmaClientProvider } from './api/context';
import type { User } from './auth/types';
import { deferred } from './data/testing/deferred.test-support';
import type { AppRoute } from './routing/routes';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, AGENT_USAGE, agentClient } from './test/agent';
import { sandboxFixture, workspaceFixture } from './test/hierarchy';
import { renderAgentRoute } from './test/renderAgentRoute';

const user: User = {
  id: 'owner',
  handle: 'Owner',
  visitor: false,
  capabilities: ['use_own_sandboxes', 'delete_own_sandbox', 'create_sandbox'],
};
const currentAgent = AGENT_DETAIL.id;
const otherAgent = 'agt_other';

afterEach(() => {
  localStorage.clear();
  sessionStorage.clear();
});

async function setup(
  status: 'deleted' | 'working' | 'stopped' | 'ready' = 'stopped',
  otherReady = false,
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
  const sandbox = { ...sandboxFixture(), owner: user.id, workspaces: [workspace] };
  const write = vi.fn(() => receipt.promise);
  const client = agentClient({
    listSandboxes: async () => ({ items: [sandbox] }),
    readSandbox: async () => sandbox,
    readWorkspace: async () => workspace,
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
  const draw = (route: AppRoute = { kind: 'agent', agentId: currentAgent }) => (
    <CmaClientProvider client={client}>
      <Console user={user} route={route} onNavigate={navigate} onSignOut={vi.fn()} />
    </CmaClientProvider>
  );
  const view = await renderAgentRoute(() => render(draw()));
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

async function choose(row: string, action: string, confirm: string) {
  fireEvent.click(await screen.findByRole('button', { name: row }));
  fireEvent.click(screen.getByRole('menuitem', { name: action }));
  const dialog = await screen.findByRole('dialog');
  fireEvent.click(within(dialog).getByRole('checkbox'));
  const button = within(dialog).getByRole('button', { name: confirm });
  await waitFor(() => expect(button).toBeEnabled());
  await act(async () => fireEvent.click(button));
}

it.each(['Agent', 'Sandbox'] as const)(
  'replaces the Agent address after accepting deletion of its %s',
  async (target) => {
    const { navigate, receipt, write } = await setup();
    if (target === 'Agent') await choose('Options for Agent one', 'Delete', 'Delete Agent');
    else {
      fireEvent.click(await screen.findByRole('button', { name: 'Environments' }));
      await choose('Options for Atlas', 'Delete', 'Request deletion');
    }
    expect(write).toHaveBeenCalledOnce();
    expect(navigate).not.toHaveBeenCalled();
    await act(async () => receipt.resolve());
    expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'home' }, { replace: true });
  },
);

it('leaves the open Agent in place when another Agent is deleted', async () => {
  const { navigate, receipt, write } = await setup();
  await choose('Options for Other Agent', 'Delete', 'Delete Agent');
  await act(async () => receipt.resolve());
  expect(write).toHaveBeenCalledExactlyOnceWith(otherAgent, expect.anything());
  expect(navigate).not.toHaveBeenCalled();
  expect(screen.getByRole('heading', { name: AGENT_DETAIL.title })).toBeVisible();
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
