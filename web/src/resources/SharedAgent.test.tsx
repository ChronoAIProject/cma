import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';
import { AGENT_TRANSCRIPT } from '../test/agent';
import type { AgentEvent, AgentLiveEvent, ResourcePage } from '../api/types';
import { prepareAgentRoute } from '../test/renderAgentRoute';
import { deferred } from '../data/testing/deferred.test-support';
import { loadSharedAgent } from './loadSharedAgent';
import { openSharedAgentMessages } from './openSharedAgentMessages';
import {
  detail,
  fixture,
  sharedHistoryEvents,
  sharedHistoryTranscript,
} from '../test/sharedAgentFixture';

import { registerSharedAgentReplayCases } from '../test/sharedAgentReplayCases';
import { registerSharedAgentAccessCases } from '../test/sharedAgentAccessCases';

vi.mock('./openSharedAgentMessages', { spy: true });

beforeAll(prepareAgentRoute);
afterEach(() => vi.useRealTimers());

it('retains an unsaved file draft when write access is withdrawn but read access remains', async () => {
  const test = fixture(['view_details', 'view_history', 'view_files', 'operate_agent'], {
    files: {
      list: async () => [
        { path: 'notes.txt', name: 'notes.txt', kind: 'file', size_bytes: 5, hidden: false },
      ],
      read: async () => ({
        path: 'notes.txt',
        size_bytes: 5,
        sha256: 'a'.repeat(64),
        content_base64: btoa('Notes'),
      }),
      download: async () => new Blob(['Notes']),
      write: async () => {
        throw new Error('No save is requested');
      },
      remove: async () => {
        throw new Error('No deletion is requested');
      },
    },
  });
  test.show();
  await userEvent.click(await screen.findByRole('button', { name: 'Show Agent files' }));
  await userEvent.click(screen.getByRole('tab', { name: 'Files' }));
  await userEvent.click(await screen.findByRole('button', { name: 'notes.txt' }));
  const editor = await screen.findByRole('textbox', { name: 'Contents of notes.txt' });
  fireEvent.change(editor, { target: { value: 'Keep this unsaved draft' } });
  test.state.capabilities = ['view_details', 'view_history', 'view_files'];
  test.state.policy += 1;
  fireEvent.focus(window);
  await waitFor(() =>
    expect(screen.queryByRole('button', { name: 'Save' })).not.toBeInTheDocument(),
  );
  expect(await screen.findByRole('textbox', { name: 'Contents of notes.txt' })).toHaveValue(
    'Keep this unsaved draft',
  );
  expect(editor).toHaveAttribute('readonly');
});

it('opens a narrow shared deep link without private ancestry, runtime or personal reads', async () => {
  const test = fixture();
  test.show();
  expect(await screen.findByRole('heading', { name: detail.title })).toBeInTheDocument();
  expect(
    await screen.findByText(/Your current access does not allow interaction/),
  ).toBeInTheDocument();
  expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
  expect(screen.getByRole('note')).toHaveTextContent('Shared by Alex Chen');
  expect(screen.getByRole('note')).toHaveTextContent('View-only access');
  expect(screen.queryByRole('button', { name: 'Permission mode' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /^Model and reasoning effort:/ })).toBeNull();
  for (const read of [
    test.readAgent,
    test.readWorkspace,
    test.readSandbox,
    test.readAgentResources,
  ])
    expect(read).not.toHaveBeenCalled();
  const access = screen.getByRole('region', { name: 'Shared Agent access' });
  expect(await within(access).findByText('Created manually')).toBeVisible();
  expect(screen.queryByRole('link', { name: /^Sandbox ·/ })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Show Agent files' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /Agent details/i })).not.toBeInTheDocument();
});

it('allows a writable shared Agent to change settings and checks current access before each update', async () => {
  const defaults = {
    model: 'gpt-6',
    reasoning_effort: 'high',
    permission_mode: 'autonomous',
  } as const;
  const update = vi.fn(async (_id, body) => body);
  const test = fixture(['view_details', 'view_history', 'interact', 'operate_agent'], {
    readAgentSettings: vi.fn(async () => defaults),
    readAgentModels: vi.fn(async () => [{ id: 'gpt-6', label: 'GPT-6', available: true }]),
    updateAgentSettings: update,
  });
  test.show();
  const user = userEvent.setup();
  const permission = await screen.findByRole('button', { name: 'Permission mode' });
  expect(screen.getByRole('note')).toHaveTextContent('View and write access');
  await user.click(permission);
  await user.click(screen.getByRole('menuitemradio', { name: 'Guarded' }));
  await user.click(screen.getByRole('button', { name: 'Apply settings' }));
  await screen.findByText('Settings applied to this Agent.');
  expect(update).toHaveBeenCalledOnce();
  expect(update.mock.calls[0]?.[1]).toMatchObject({ permission_mode: 'guarded' });
  await user.click(permission);
  await user.click(screen.getByRole('menuitemradio', { name: 'Autonomous' }));
  test.state.capabilities = ['view_details', 'view_history'];
  await user.click(screen.getByRole('button', { name: 'Apply settings' }));
  await screen.findByText(/Your current access does not allow interaction/);
  expect(update).toHaveBeenCalledOnce();
  expect(screen.queryByRole('button', { name: 'Permission mode' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /^Model and reasoning effort:/ })).toBeNull();
});

/** "Review it" is pressed while the page saves other settings of the Agent. */
async function pressedWhileSaving() {
  const defaults = {
    model: 'gpt-6',
    reasoning_effort: 'high',
    permission_mode: 'autonomous',
  } as const;
  const applied = deferred<void>();
  const test = fixture(['view_details', 'view_history', 'interact', 'operate_agent'], {
    readAgentSettings: vi.fn(async () => defaults),
    readAgentModels: vi.fn(async () => [{ id: 'gpt-6', label: 'GPT-6', available: true }]),
    updateAgentSettings: vi.fn(async (_id, body) => {
      await applied.promise;
      return body;
    }),
  });
  test.show();
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: 'Permission mode' }));
  await user.click(screen.getByRole('menuitemradio', { name: 'Guarded' }));
  await user.click(screen.getByRole('button', { name: 'Apply settings' }));
  const box = screen.getByRole('textbox', { name: 'Message' });
  const send = screen.getByRole('button', { name: 'Send message' });
  await user.type(box, 'Review it');
  await user.click(send);
  expect(send).toHaveAttribute('aria-busy', 'true');
  const endSaving = async () => {
    await act(async () => applied.resolve());
    await screen.findByText('Settings applied to this Agent.');
  };
  const sent = () => test.fetch.mock.calls.filter(([url]) => String(url).endsWith('/input'));
  return { user, box, send, endSaving, sent };
}

it('shows that a press waits for the settings, and ends it if the text is changed', async () => {
  const { user, box, send, endSaving, sent } = await pressedWhileSaving();
  expect(screen.queryByText('Draft only')).toBeNull();
  await user.type(box, ' again');
  expect(send).toHaveAttribute('aria-busy', 'false');
  expect(screen.getByText(/^Your message wasn’t sent, because you changed it\./)).toBeVisible();
  await endSaving();
  expect(sent()).toHaveLength(0);
  expect(box).toHaveValue('Review it again');
  await user.click(send);
  await waitFor(() => expect(sent()).toHaveLength(1));
  await waitFor(() => expect(screen.queryByText(/^Your message wasn’t sent/)).toBeNull());
});

it('sends once if the settings are saved before the messages of the page are open', async () => {
  const opened = deferred<void>();
  vi.mocked(openSharedAgentMessages).mockImplementationOnce(async (...page) => {
    await opened.promise;
    // Only this first call is held.
    return openSharedAgentMessages(...page);
  });
  const { box, send, endSaving, sent } = await pressedWhileSaving();
  await endSaving();
  expect(sent()).toHaveLength(0);
  expect(send).toHaveAttribute('aria-busy', 'true');
  await act(async () => opened.resolve());
  await waitFor(() => expect(sent()).toHaveLength(1));
  expect(box).toHaveValue('');
  expect(send).toHaveAttribute('aria-busy', 'false');
  expect(sent()).toHaveLength(1);
});

it('allows current admin interaction through the public SDK and removes it on downgrade', async () => {
  const test = fixture(['view_details', 'view_history', 'interact', 'resolve_approval']);
  test.show();
  const user = userEvent.setup();
  const composer = await screen.findByRole('textbox', { name: 'Message' });
  const form = within(screen.getByRole('form', { name: 'Message Agent' }));
  expect(form.getByRole('button', { name: /^Context usage:/ })).toBeVisible();
  expect(form.queryByRole('button', { name: /^Model and reasoning effort:/ })).toBeNull();
  expect(form.queryByRole('button', { name: 'Permission mode' })).toBeNull();
  await user.type(composer, 'Review as the current admin');
  await user.click(screen.getByRole('button', { name: 'Send message' }));
  await waitFor(() =>
    expect(test.fetch.mock.calls.some(([url]) => String(url).endsWith('/input'))).toBe(true),
  );
  expect(test.fetch.mock.calls.filter(([url]) => String(url).endsWith('/input'))).toHaveLength(1);
  test.state.capabilities = ['view_details', 'view_history'];
  await user.click(await screen.findByRole('button', { name: 'Refresh access' }));
  expect(
    await screen.findByText(/Your current access does not allow interaction/),
  ).toBeInTheDocument();
  expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
});

it('clears a revoked shared page and aborts its open stream without signing out', async () => {
  const test = fixture();
  const streams: AbortSignal[] = [];
  test.web.replayAgent = async (_id, options) =>
    new Promise<void>((resolve) => {
      streams.push(options.signal!);
      options.signal?.addEventListener('abort', () => resolve(), { once: true });
    });
  test.show();
  await screen.findByText(/Your current access does not allow interaction/);
  await waitFor(() => expect(streams.length).toBe(1));
  test.state.revoked = true;
  await userEvent.setup().click(await screen.findByRole('button', { name: 'Refresh access' }));
  expect(
    await screen.findByRole('heading', { name: 'Task unavailable in this account' }),
  ).toBeInTheDocument();
  expect(screen.queryByText(detail.title)).not.toBeInTheDocument();
  expect(streams.every((signal) => signal.aborted)).toBe(true);
  expect(screen.getByRole('button', { name: 'Account menu for Reader' })).toBeInTheDocument();
});

it('discards history buffered across a policy change', async () => {
  const test = fixture();
  test.web.readAgentTranscript = async () => {
    test.state.policy += 1;
    return AGENT_TRANSCRIPT;
  };
  await expect(
    loadSharedAgent(test.web, test.sdk, 'agt_1', new AbortController().signal),
  ).rejects.toThrow('Agent access changed');
});

it('shares the authorized conversation observation with the computer and clears revoked output', async () => {
  let deliver: ((event: AgentLiveEvent) => void) | undefined;
  const replayAgent = vi.fn(async (_id, options) => {
    deliver = options.onEvent;
    await new Promise<void>((resolve) =>
      options.signal.addEventListener('abort', () => resolve(), { once: true }),
    );
  });
  const test = fixture(['view_details', 'view_history'], {
    readAgentTranscript: async () => sharedHistoryTranscript,
    readAgentEvents: async () => ({
      items: sharedHistoryEvents.map((event) =>
        event.kind.type === 'tool_call_started'
          ? { ...event, kind: { ...event.kind, kind: 'execute', title: 'printf shared-proof' } }
          : event.kind.type === 'tool_call_updated'
            ? {
                ...event,
                kind: { ...event.kind, output: { text: 'shared-proof', truncated: false } },
              }
            : event,
      ),
    }),
    replayAgent,
  });
  test.show();
  await userEvent.click(await screen.findByRole('button', { name: /Ran 1 command/i }));
  await userEvent.click(await screen.findByRole('button', { name: 'View in Operations' }));
  expect(await screen.findByText('shared-proof', { exact: true })).toBeInTheDocument();
  expect(screen.queryByRole('tab', { name: 'Screen' })).toBeNull();
  expect(replayAgent).toHaveBeenCalledOnce();
  test.state.capabilities = ['view_details'];
  test.state.policy += 1;
  fireEvent.focus(window);
  await waitFor(() =>
    expect(screen.queryByText('shared-proof', { exact: true })).not.toBeInTheDocument(),
  );
  await act(async () =>
    deliver?.({
      type: 'TOOL_CALL_END',
      threadId: 'agt_1',
      runId: '1',
      toolCallId: 'read',
      'cma:output': { text: 'shared-proof', truncated: false },
    }),
  );
  expect(screen.queryByText('shared-proof', { exact: true })).not.toBeInTheDocument();
});

it('does not invent an operation or status from output without a recorded call', async () => {
  let deliver: ((event: AgentLiveEvent) => void) | undefined;
  const fixtureView = fixture(['view_details', 'view_history'], {
    readAgentTranscript: async () => ({ agentId: 'agt_1', throughSeq: 0, turns: [] }),
    readAgentEvents: async () => ({ items: [] }),
    replayAgent: async (_agent, options) => {
      deliver = options.onEvent;
      await new Promise<void>((resolve) =>
        options.signal?.addEventListener('abort', () => resolve(), { once: true }),
      );
    },
  });
  fixtureView.show();
  await waitFor(() => expect(deliver).toBeDefined());
  await act(async () =>
    deliver?.({
      type: 'CUSTOM',
      name: 'cma.tool_output_reported',
      threadId: 'agt_1',
      runId: '1',
      value: { toolCallId: 'unobserved-call', output: { text: 'partial proof', truncated: false } },
    }),
  );
  expect(screen.queryByText('Tool call', { exact: true })).not.toBeInTheDocument();
});

it('sends with current access before the shared transcript or rich history arrives', async () => {
  let finish!: (value: typeof AGENT_TRANSCRIPT) => void;
  const transcript = new Promise<typeof AGENT_TRANSCRIPT>((resolve) => {
    finish = resolve;
  });
  const readAgentEvents = vi.fn(() => new Promise<ResourcePage<AgentEvent, number>>(() => {}));
  const readAgentTranscript = vi.fn(() => transcript);
  const test = fixture(['view_details', 'view_history', 'interact'], {
    readAgentTranscript,
    readAgentEvents,
  });
  test.show();
  const user = userEvent.setup();
  const composer = await screen.findByRole('textbox', { name: 'Message' });
  await user.type(composer, 'Start while history is loading.');
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Send message' }));
  await waitFor(() => expect(composer).toHaveValue(''));
  expect(test.fetch.mock.calls.filter(([url]) => String(url).endsWith('/input'))).toHaveLength(1);
  expect(readAgentTranscript).toHaveBeenCalledOnce();
  expect(readAgentEvents).not.toHaveBeenCalled();
  await user.type(composer, 'Keep my next draft');
  await act(async () => finish(AGENT_TRANSCRIPT));
  await screen.findByText('The repository is ready.');
  expect(readAgentEvents).toHaveBeenCalledOnce();
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
  expect(composer).toHaveValue('Keep my next draft');
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
});

it('refuses a send after shared access is revoked while history is still pending', async () => {
  let historySignal: AbortSignal | undefined;
  const test = fixture(['view_details', 'view_history', 'interact'], {
    readAgentTranscript: (_id, options) => {
      historySignal = options?.signal;
      return new Promise(() => {});
    },
  });
  test.show();
  const user = userEvent.setup();
  const composer = await screen.findByRole('textbox', { name: 'Message' });
  await user.type(composer, 'Do not submit after revocation');
  test.state.revoked = true;
  await user.click(screen.getByRole('button', { name: 'Send message' }));
  await screen.findByRole('heading', { name: 'Task unavailable in this account' });
  expect(test.fetch.mock.calls.some(([url]) => String(url).endsWith('/input'))).toBe(false);
  expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
  expect(historySignal?.aborted).toBe(true);
});

it('keeps a message without a clear answer and withholds upstream details', async () => {
  const test = fixture(['view_details', 'view_history', 'interact']);
  const upstreamDetail = 'agent-1234567890abcdef1234567890abcdef: invalid authority';
  const input = vi.spyOn(test.sdk.agents, 'input').mockRejectedValueOnce(new Error(upstreamDetail));
  test.show();
  const user = userEvent.setup();
  const composer = await screen.findByRole('textbox', { name: 'Message' });
  await user.type(composer, 'Check the invoices');
  await user.click(screen.getByRole('button', { name: 'Send message' }));
  const line = within(await screen.findByRole('region', { name: 'Message status' }));
  expect(await line.findByText('Awaiting confirmation')).toBeVisible();
  expect(line.getByText('Check the invoices')).toBeVisible();
  expect(line.getByText(/“Dismiss” hides it here and does not take it back\./)).toBeVisible();
  expect(screen.queryByText(upstreamDetail)).not.toBeInTheDocument();
  expect(composer).toHaveValue('');

  await user.click(line.getByRole('button', { name: 'Try again' }));
  await waitFor(() => expect(input).toHaveBeenCalledTimes(2));
  const [first, second] = input.mock.calls;
  expect(second![1]).toEqual({ text: 'Check the invoices' });
  expect(second![2].idempotencyKey).toBe(first![2].idempotencyKey);
  await waitFor(() =>
    expect(screen.queryByRole('region', { name: 'Message status' })).not.toBeInTheDocument(),
  );
});

registerSharedAgentReplayCases();
registerSharedAgentAccessCases();
