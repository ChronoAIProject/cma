import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { v2AgentEventHead } from '../api-client/agent-events-v2/types';
import { CmaClientProvider } from '../api/context';
import type { AgentLifecycleOperationView } from '../api/client';
import { createRestWebClient } from '../api/rest';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../test/agent';
import type { Failure, FirstMessageState, SandboxDetail } from '../api/types';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { lifecycleRecoveryKey } from '../create/lifecycleIntentStorage';
import { retainPreparationDraftOwner } from '../preparation/preparationDraftIdentity';
import { readPreparationDraft, savePreparationDraft } from '../preparation/preparationDraftStorage';
import { AgentSurface } from './AgentSurface';
import { controller } from './AgentSurface.fixture';
import { conversationFromTranscript } from './conversation';
import type { ConversationState } from './model';
import { conversationFromHead } from './transport/liveHead';
import { cursor, harness, incarnation, item } from './transport/controller.fixture';
import type { AgentV2Session } from './transport/client';
import { useAgentDraft } from './draft';
import { readAgentDraft, saveAgentDraft } from './draftStorage';
import { retainAgentDraftOwner } from './draftIdentity';
import * as connections from '../connections/preparation';

const original = 'Original task\n  Keep exact spacing';
const text = 'Follow-up draft\nReady only on my send';
const scope = { owner: 'owner', intentKey: 'original-key' };
const binding = {
  operationId: 'operation-one',
  agentId: 'agt_1',
  sandboxId: 'sbx_1',
  workspaceId: 'wsp_1',
  worktreeId: 'wkt_1',
};
const journal = lifecycleRecoveryKey({ owner: 'owner' }, binding);
const queued: AgentLifecycleOperationView = {
  id: 'operation-one',
  status: 'running',
  phase: 'agent_startup',
  agent_id: 'agt_1',
  events: [],
  accepted_at: '2026-11-23T00:00:00Z',
};
beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  retainPreparationDraftOwner('owner');
  sessionStorage.setItem(
    journal,
    JSON.stringify({
      version: 1,
      intent: {
        key: scope.intentKey,
        body: { name: 'New task', initial_message: original, machine_included: true },
        receipt: { id: queued.id },
        agentId: 'agt_1',
      },
    }),
  );
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function fixture(readStatus?: NonNullable<ReturnType<typeof agentClient>['readAgentLifecycle']>) {
  let operation = queued;
  const create = vi.fn();
  const send = vi.fn();
  const reload = vi.fn();
  const onNavigate = vi.fn();
  const read = vi.fn(readStatus ?? (async () => operation));
  const client = agentClient({ readAgentLifecycle: read, createAgentLifecycle: create });
  const detail = {
    ...AGENT_DETAIL,
    title: undefined,
    runtimeMetadata: { description: original, descriptionSource: 'prompt_preview' as const },
    status: 'starting' as const,
    firstMessage: {
      state: 'queued' as const,
      purpose: 'task' as const,
      queuedAt: queued.accepted_at!,
    },
  };
  const connection = vi.spyOn(connections, 'readAgentConnections');
  function Host({
    started = false,
    working = false,
    environmentReady = false,
    failure,
    sandboxFailure,
    observedSandbox,
    stale = false,
    deleteSandbox = true,
    authority,
    owner = 'owner',
    authEpoch = 7,
    firstMessage,
    history,
    conversation,
    paused = false,
    inputAllowed = true,
    v2,
  }: {
    readonly started?: boolean;
    readonly working?: boolean;
    readonly environmentReady?: boolean;
    readonly failure?: Failure;
    readonly sandboxFailure?: Failure;
    readonly observedSandbox?: SandboxDetail;
    readonly stale?: boolean;
    readonly deleteSandbox?: boolean;
    readonly authority?: { readonly startedAt: number; readonly authEpoch?: number };
    readonly owner?: string;
    readonly authEpoch?: number;
    readonly firstMessage?: FirstMessageState;
    readonly history?: 'loading' | 'unavailable';
    readonly conversation?: ConversationState;
    readonly paused?: boolean;
    readonly inputAllowed?: boolean;
    readonly v2?: AgentV2Session;
  }) {
    const draft = useAgentDraft(client, owner, 'agt_1');
    const state = {
      status: 'ready' as const,
      v2,
      detail: failure
        ? { ...detail, status: 'failed' as const, failure }
        : working
          ? { ...detail, status: 'working' as const }
          : started
            ? AGENT_DETAIL
            : environmentReady
              ? {
                  ...detail,
                  firstMessage: firstMessage ?? detail.firstMessage,
                  status: paused ? ('paused' as const) : ('ready' as const),
                }
              : detail,
      workspace: workspaceFixture(),
      historyLoading: history === 'loading',
      historyUnavailable: history === 'unavailable',
      conversation:
        conversation ??
        conversationFromTranscript(started ? AGENT_TRANSCRIPT : { ...AGENT_TRANSCRIPT, turns: [] }),
    };
    return (
      <CmaClientProvider client={client}>
        <AgentSurface
          agentId="agt_1"
          viewerId={owner}
          lifecycleClient={client}
          draft={draft}
          accessAuthorized

          onNavigate={onNavigate}
          permissions={{
            createWorkspace: false,
            createAgent: false,
            pauseSandbox: false,
            deleteSandbox,
            removeWorkspace: false,
            stopAgent: false,
            deleteAgent: false,
            exportHistory: false,
          }}
          firstSendContext={{ authEpoch, visible: true }}
          controller={controller(state, undefined, {
            send,
            reload,
            inputAvailability: { allowed: inputAllowed },
            setupAuthority: authority && {
              startedAt: authority.startedAt,
              scope: {
                client,
                agentId: 'agt_1',
                viewerId: 'owner',
                authEpoch: authority.authEpoch ?? 7,
              },
            },
            progressObservation: sandboxFailure
              ? {
                  sandbox: {
                    ...sandboxFixture(),
                    id: detail.sandbox.id,
                    status: 'failed',
                    failure: sandboxFailure,
                  },
                  stale: false,
                }
              : observedSandbox && { sandbox: observedSandbox, stale },
          })}
        />
      </CmaClientProvider>
    );
  }
  return {
    Host,
    create,
    send,
    reload,
    read,
    connection,
    onNavigate,
    succeed: () => {
      operation = { ...queued, status: 'succeeded' };
    },
  };
}

function interruptedDesktop() {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date', 'performance'] });
  const advances = [
    ['sandbox_ready', 'running'],
    ['sandbox_ready', 'ready'],
    ['key_scope_ready', 'running'],
    ['key_scope_ready', 'ready'],
    ['workspace_runtime', 'running'],
    ['workspace_runtime', 'ready'],
    ['agent_startup', 'running'],
    ['agent_startup', 'ready'],
  ] as const;
  const events = advances.map(([phase, status], index) => ({
    sequence: index + 1,
    phase,
    status,
    message: phase,
    occurred_at: queued.accepted_at!,
  }));
  const refused = () =>
    Response.json(
      { status: 503, code: 'store_failed', retryable: false },
      { status: 503, headers: { 'Retry-After': '3' } },
    );
  const complete = () => Response.json({ ...queued, status: 'succeeded', events });
  const fetcher = vi
    .fn<typeof fetch>()
    .mockImplementationOnce(async () =>
      Response.json({ ...queued, phase: 'key_scope_ready', events: events.slice(0, 3) }),
    )
    .mockImplementationOnce(async () => refused())
    .mockImplementation(async () => complete());
  const client = createRestWebClient(createClient({ baseUrl: 'https://cma.test', fetch: fetcher }));
  return { ...fixture(client.readAgentLifecycle), fetcher, refused, complete };
}

const advance = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms));
const retrySetup = () => screen.getByRole('button', { name: 'Retry setup status' });
function openSetupDetails() {
  const details = screen.getByText('Setup details').closest('details')!;
  details.open = true;
  fireEvent(details, new Event('toggle'));
  return details;
}
const setupStep = (label: string) =>
  within(screen.getByRole('list', { name: 'Agent setup steps' }))
    .getByText(label)
    .closest('li');

it('retires an unreadable setup notice once a turn starts without forgetting the receipt', async () => {
  const h = interruptedDesktop();
  const view = render(<h.Host />);
  await advance(251);
  expect(retrySetup()).toBeEnabled();
  view.rerender(<h.Host working />);
  await advance(0);
  expect(screen.getByRole('textbox', { name: 'Message' })).toBeVisible();
  expect(screen.queryByText(/Task status couldn't be read/)).toBeNull();
  expect(screen.queryByRole('button', { name: 'Retry setup status' })).toBeNull();
  view.rerender(<h.Host started />);
  await advance(0);
  expect(screen.queryByRole('button', { name: 'Retry setup status' })).toBeNull();
  expect(sessionStorage.getItem(journal)).toContain('operation-one');
  expect(h.read).toHaveBeenCalledTimes(2);
  expect(h.create).not.toHaveBeenCalled();
});

it('keeps the retry available when a saved follow-up still needs setup verification', async () => {
  savePreparationDraft(scope, undefined, text, binding);
  const h = interruptedDesktop();
  render(<h.Host working />);
  await advance(251);
  expect(retrySetup()).toBeEnabled();
  expect(readPreparationDraft(scope)?.text).toBe(text);
});

it('keeps a confirmed setup failure visible beside an active conversation', async () => {
  const h = fixture(async () => ({ ...queued, status: 'failed', error: 'Setup needs attention.' }));
  render(<h.Host working />);
  expect(await screen.findByText('Setup needs attention.')).toBeVisible();
});

it('keeps an identity mismatch actionable even after the task starts', async () => {
  const h = fixture(async () => ({ ...queued, agent_id: 'agt_other' }));
  render(<h.Host working />);
  expect(await screen.findByText('Agent setup identity could not be verified.')).toBeVisible();
  expect(retrySetup()).toBeEnabled();
  expect(sessionStorage.getItem(journal)).toContain('operation-one');
});

it('resumes Shared Desktop setup after a fresh authorized read and coalesces a racing manual retry', async () => {
  const h = interruptedDesktop();
  const view = render(<h.Host />);
  await advance(0);
  openSetupDetails();
  expect(setupStep('Service access')).toHaveTextContent('In progress');
  await advance(200);
  const beganBeforeRefusal = performance.now();
  await advance(50);
  expect(retrySetup()).toBeEnabled();
  view.rerender(<h.Host authority={{ startedAt: beganBeforeRefusal }} />);
  await advance(5000);
  expect(h.fetcher).toHaveBeenCalledTimes(2);
  expect(sessionStorage.getItem(journal)).toContain('operation-one');

  await advance(1);
  // A new authorized read opens a single recovery slot for the original GET.
  let finish!: (response: Response) => void;
  h.fetcher.mockImplementationOnce(
    () =>
      new Promise<Response>((resolve) => {
        finish = resolve;
      }),
  );
  view.rerender(<h.Host authority={{ startedAt: performance.now() }} />);
  await advance(0);
  fireEvent.click(retrySetup());
  expect(h.fetcher).toHaveBeenCalledTimes(3);
  expect(String(h.fetcher.mock.calls[2]?.[0])).toBe(
    'https://cma.test/api/agent-manager/v1/agent-lifecycle/operation-one',
  );
  expect(h.fetcher.mock.calls[2]?.[1]?.method).toBe('GET');
  await act(async () => finish(h.complete()));
  for (const label of ['Sandbox', 'Service access', 'Workspace', 'Agent startup'])
    expect(setupStep(label)).toHaveTextContent('Ready');
  expect(screen.queryByRole('button', { name: 'Retry setup status' })).toBeNull();
  expect(h.create).not.toHaveBeenCalled();
});

it('honors Retry-After and requires explicit recovery after a repeated refusal', async () => {
  const h = interruptedDesktop();
  h.fetcher.mockImplementationOnce(async () => h.refused());
  const view = render(<h.Host />);
  await advance(251);
  view.rerender(<h.Host authority={{ startedAt: performance.now() }} />);
  await advance(2998);
  expect(h.fetcher).toHaveBeenCalledTimes(2);
  await advance(1);
  expect(h.fetcher).toHaveBeenCalledTimes(3);
  await advance(4000);
  view.rerender(<h.Host authority={{ startedAt: performance.now() }} />);
  await advance(5000);
  expect(h.fetcher).toHaveBeenCalledTimes(3);
  fireEvent.click(retrySetup());
  await advance(0);
  expect(h.fetcher).toHaveBeenCalledTimes(4);
  openSetupDetails();
  expect(setupStep('Agent startup')).toHaveTextContent('Ready');
  expect(h.create).not.toHaveBeenCalled();
});

it('ignores evidence from a different auth epoch and drops recovery on an owner change', async () => {
  const h = interruptedDesktop();
  const view = render(<h.Host />);
  await advance(500);
  view.rerender(<h.Host authority={{ startedAt: performance.now(), authEpoch: 6 }} />);
  await advance(3000);
  expect(h.fetcher).toHaveBeenCalledTimes(2);
  let finish!: (response: Response) => void;
  h.fetcher.mockImplementationOnce(
    () =>
      new Promise<Response>((resolve) => {
        finish = resolve;
      }),
  );
  view.rerender(<h.Host authority={{ startedAt: performance.now() }} />);
  await advance(0);
  expect(h.fetcher).toHaveBeenCalledTimes(3);
  view.rerender(<h.Host owner="different-owner" />);
  await act(async () => finish(h.complete()));
  openSetupDetails();
  expect(screen.queryByRole('list', { name: 'Agent setup steps' })).toBeNull();
  expect(h.fetcher.mock.calls[2]?.[1]?.signal?.aborted).toBe(true);
  expect(h.create).not.toHaveBeenCalled();
});

it('shows confirmed Agent and worktree progress when reopened before the first reply without an operation receipt', () => {
  sessionStorage.removeItem(journal);
  const h = fixture();
  render(<h.Host environmentReady />);

  expect(screen.getByRole('heading', { name: 'Cloud computer ready' })).toBeVisible();
  expect(screen.getByText('Setup details').closest('details')).not.toHaveAttribute('open');
  openSetupDetails();
  const history = screen.getByRole('region', { name: 'Recorded setup progress' });
  expect(history).toBeVisible();
  expect(within(history).getByText('Creating worktree').closest('li')).toHaveTextContent('Done');
  expect(within(history).getByText('Preparing the agent').closest('li')).toHaveTextContent('Done');

  expect(screen.queryByRole('list', { name: 'Agent setup steps' })).toBeNull();
  expect(h.read).not.toHaveBeenCalled();
  expect(h.send).not.toHaveBeenCalled();
});

it.each([
  ['loading', 1],
  ['unavailable', 1],
  ['unavailable', undefined],
] as const)(
  'reopens the composer after a failed first task with %s history and turn %s',
  async (history, turnSequence) => {
    sessionStorage.removeItem(journal);
    retainAgentDraftOwner('owner');
    saveAgentDraft('owner', 'agt_1', { content: text, attachments: [], revision: 'follow-up' });
    const h = fixture();
    const firstMessage = {
      purpose: 'task',
      state: 'failed',
      queuedAt: queued.accepted_at!,
      turnSequence,
    } as const;
    const reopen = () =>
      render(<h.Host environmentReady firstMessage={firstMessage} history={history} />);
    const view = reopen();
    const composer = screen.getByRole('textbox', { name: 'Message' });
    expect(composer).toHaveValue(text);
    if (turnSequence === undefined) {
      expect(screen.getByRole('alert')).toHaveTextContent(/^First message failed$/);
    } else {
      expect(screen.queryByText('First task failed')).not.toBeInTheDocument();
    }
    expect(screen.queryByRole('heading', { name: 'Cloud computer ready' })).toBeNull();
    expect(h.create).not.toHaveBeenCalled();
    expect(h.send).not.toHaveBeenCalled();
    view.unmount();
    reopen();
    expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue(text);
    await act(async () => {});
    expect(h.create).not.toHaveBeenCalled();
    expect(h.send).not.toHaveBeenCalled();
  },
);

it('retains the follow-up when a failed first task moves from setup through Sandbox resume', async () => {
  const h = fixture();
  const view = render(<h.Host />);
  const field = await screen.findByRole('textbox', { name: 'Follow-up message' });
  fireEvent.change(field, { target: { value: text } });
  h.succeed();
  const firstMessage = {
    purpose: 'task',
    state: 'failed',
    queuedAt: queued.accepted_at!,
    turnSequence: 1,
  } as const;
  view.rerender(
    <h.Host
      environmentReady
      paused
      inputAllowed={false}
      firstMessage={firstMessage}
      history="loading"
    />,
  );
  const composer = await screen.findByRole('textbox', { name: 'Message' });
  await waitFor(() => expect(composer).toHaveValue(text));
  expect(screen.queryByText('First task failed')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();

  view.rerender(<h.Host environmentReady firstMessage={firstMessage} history="unavailable" />);
  expect(composer).toHaveValue(text);
  expect(h.create).not.toHaveBeenCalled();
  expect(h.send).not.toHaveBeenCalled();
});

it.each(['head', 'completed', 'interrupted', 'first interrupted'] as const)(
  'retires the first-task banner when %s identifies a later turn during replay',
  (observed) => {
    sessionStorage.removeItem(journal);
    const h = fixture();
    const firstMessage = {
      purpose: 'task',
      state: 'failed',
      queuedAt: queued.accepted_at!,
      turnSequence: 10,
    } as const;
    const view = render(<h.Host environmentReady firstMessage={firstMessage} />);
    expect(screen.getByText('First task failed')).toBeVisible();
    const later =
      observed === 'head'
        ? conversationFromHead(
            v2AgentEventHead(
              {
                object: 'cma.agent.event_head',
                schema_version: 1,
                agent_id: 'agt_1',
                incarnation,
                through_cursor: cursor(24),
                active_turn: {
                  ...item(20, null),
                  kind: { type: 'turn_started', turn_sequence: 20 },
                  response_binding: null,
                },
              },
              'agt_1',
            ),
          )
        : conversationFromTranscript({
            agentId: 'agt_1',
            throughSeq: 24,
            turns: [
              {
                turnSequence: observed === 'first interrupted' ? 10 : 20,
                startedAt: queued.accepted_at!,
                ownerMessage: '',
                agentMessages: [],
                messages: [],
                outcome: { type: observed === 'first interrupted' ? 'interrupted' : observed },
              },
            ],
          });
    view.rerender(
      <h.Host
        environmentReady
        firstMessage={firstMessage}
        history="loading"
        conversation={later}
      />,
    );
    expect(screen.queryByText('First task failed')).not.toBeInTheDocument();
    expect(h.send).not.toHaveBeenCalled();
  },
);

it('remembers a dismissed first failure for one owner and one attempt', async () => {
  sessionStorage.removeItem(journal);
  const h = fixture();
  const firstMessage = {
    purpose: 'task',
    state: 'failed',
    queuedAt: queued.accepted_at!,
    turnSequence: 10,
  } as const;
  const draw = (owner = 'owner', attempt: FirstMessageState = firstMessage) => (
    <h.Host environmentReady owner={owner} firstMessage={attempt} />
  );
  const first = render(draw());
  const dismiss = screen.getByRole('button', { name: 'Dismiss first task failure' });
  dismiss.focus();
  await userEvent.keyboard('{Enter}');
  expect(screen.queryByText('First task failed')).not.toBeInTheDocument();
  expect(screen.getByRole('textbox', { name: 'Message' })).toHaveFocus();
  first.unmount();

  const reopened = render(draw());
  expect(screen.queryByText('First task failed')).not.toBeInTheDocument();
  reopened.rerender(draw('another-owner'));
  expect(screen.getByText('First task failed')).toBeVisible();
  reopened.rerender(draw());
  expect(screen.queryByText('First task failed')).not.toBeInTheDocument();
  reopened.rerender(draw('owner', { ...firstMessage, turnSequence: 12 }));
  expect(screen.getByText('First task failed')).toBeVisible();
  expect(h.send).not.toHaveBeenCalled();
  expect(h.create).not.toHaveBeenCalled();
});

it('offers navigation to cancellation review inside setup details for a fresh owned Sandbox', () => {
  const h = fixture();
  const observedSandbox = { ...sandboxFixture('provisioning'), owner: 'owner' };
  const view = render(<h.Host observedSandbox={observedSandbox} />);
  expect(screen.queryByRole('button', { name: 'View cancellation options' })).toBeNull();
  const details = openSetupDetails();
  fireEvent.click(within(details).getByRole('button', { name: 'View cancellation options' }));
  expect(h.onNavigate).toHaveBeenCalledExactlyOnceWith({ kind: 'sandbox', sandboxId: 'sbx_1' });
  expect(screen.queryByText(/removes the environment and all Agents/)).toBeNull();
  view.rerender(<h.Host observedSandbox={observedSandbox} stale />);
  expect(screen.queryByRole('button', { name: 'View cancellation options' })).toBeNull();
  view.rerender(<h.Host observedSandbox={observedSandbox} deleteSandbox={false} />);
  expect(screen.queryByRole('button', { name: 'View cancellation options' })).toBeNull();
  view.rerender(<h.Host observedSandbox={{ ...observedSandbox, owner: 'different-owner' }} />);
  expect(screen.queryByRole('button', { name: 'View cancellation options' })).toBeNull();
  expect(h.create).not.toHaveBeenCalled();
  expect(h.send).not.toHaveBeenCalled();
});

it.each(['failure', 'sandboxFailure'] as const)(
  'shows a recorded %s without a browser creation receipt',
  async (failureProp) => {
    sessionStorage.removeItem(journal);
    const h = fixture();
    const failure = {
      class: 'terminal',
      detail: 'The Agent process could not start.',
    };
    const { container } = render(<h.Host {...{ [failureProp]: failure }} />);
    expect(await screen.findByRole('heading', { name: 'Setup needs attention' })).toBeVisible();
    expect(screen.getByRole('alert')).toHaveTextContent(failure.detail);
    expect(screen.getByRole('alert')).toHaveTextContent(
      'Review its environment before trying again.',
    );
    expect(screen.getByRole('status')).toHaveTextContent('Setup needs attention');
    const field = screen.getByRole('textbox', { name: 'Follow-up message' });
    expect(field).toHaveAttribute('placeholder', 'Keep or copy your draft');
    expect(field).toHaveAccessibleDescription(
      'Setup stopped. Sending is unavailable. Keep this draft here or copy it to use after resolving the setup issue.',
    );
    expect(screen.getByRole('button', { name: /^Send$/ })).toBeDisabled();
    expect(screen.queryByText('Preparing cloud computer')).toBeNull();
    expect(container.querySelectorAll('.agent-mascot__poster')).toHaveLength(1);
    expect(container.querySelector('.agent-mascot__sprite')).toBeNull();
  },
);

it('uses one bound preparation view and transfers only the follow-up into the mounted Agent draft after real activity', async () => {
  const source = savePreparationDraft(scope, undefined, text, binding);
  const h = fixture();
  const view = render(<h.Host />);
  expect(
    await screen.findByRole('heading', { name: 'Getting its cloud computer ready' }),
  ).toBeVisible();
  expect(screen.getAllByRole('heading', { name: 'Untitled task' })).toHaveLength(1);
  expect(document.title).toBe('Untitled task · CMA');
  expect(screen.getByRole('region', { name: 'Original request' }).textContent).toBe(original);
  expect(screen.getByText('Setup details').closest('details')).not.toHaveAttribute('open');
  openSetupDetails();
  expect(screen.getByRole('list', { name: 'Agent setup steps' })).toBeVisible();
  expect(screen.getAllByRole('region', { name: 'Agent provisioning progress' })).toHaveLength(1);
  expect(screen.getByLabelText('Follow-up message')).toHaveValue(text);
  expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
  expect(view.container.querySelectorAll('.agent-mascot__artwork')).toHaveLength(1);
  fireEvent.keyDown(screen.getByLabelText('Follow-up message'), { key: 'Enter', ctrlKey: true });
  expect(h.connection).not.toHaveBeenCalled();
  expect(h.create).not.toHaveBeenCalled();
  expect(h.send).not.toHaveBeenCalled();
  expect(readPreparationDraft(scope)).toEqual(source);
  h.succeed();
  view.rerender(<h.Host started />);
  await waitFor(() => expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue(text));
  await waitFor(() => expect(sessionStorage.getItem(journal)).toBeNull());
  expect(readPreparationDraft(scope)).toBeUndefined();
  expect(readAgentDraft('owner', 'agt_1').content).toBe(text);
  expect(screen.queryByRole('region', { name: 'Task preparation' })).not.toBeInTheDocument();
  expect(h.create).not.toHaveBeenCalled();
  expect(h.send).not.toHaveBeenCalled();
});

it('discovers a bound draft after lifecycle cleanup and refuses to replace an independent message', async () => {
  const source = savePreparationDraft(scope, undefined, text, binding);
  sessionStorage.removeItem(journal);
  retainAgentDraftOwner('owner');
  saveAgentDraft('owner', 'agt_1', {
    content: 'Independent message',
    attachments: [],
    revision: 'existing-revision',
  });
  const h = fixture();
  const view = render(<h.Host started />);
  expect(await screen.findByRole('textbox', { name: 'Message' })).toHaveValue(
    'Independent message',
  );
  expect(screen.getByLabelText('Saved follow-up draft')).toHaveValue(text);
  expect(screen.getByRole('button', { name: 'Move draft to message' })).toBeDisabled();
  expect(readPreparationDraft(scope)).toEqual(source);
  expect(h.read).not.toHaveBeenCalled();
  view.unmount();
  render(<h.Host started />);
  expect(await screen.findByLabelText('Saved follow-up draft')).toHaveValue(text);
  expect(readPreparationDraft(scope)).toEqual(source);
  expect(h.send).not.toHaveBeenCalled();
});

it('keeps the Agent draft untouched while the accepted original request is still being prepared', async () => {
  const h = fixture();
  render(<h.Host />);
  const input = await screen.findByLabelText('Follow-up message');
  fireEvent.change(input, { target: { value: text } });
  await act(async () => {});
  expect(readAgentDraft('owner', 'agt_1').content).toBe('');
  expect(readPreparationDraft(scope)?.text).toBe(text);
  expect(readPreparationDraft(scope)?.binding).toEqual(binding);
  expect(sessionStorage.getItem(journal)).toContain(original.replaceAll('\n', '\\n'));
  expect(h.create).not.toHaveBeenCalled();
  expect(h.send).not.toHaveBeenCalled();
});

it.each(['recovery_required', 'dispatch_fenced'] as const)(
  'shows verified history and keeps Send locked when the first task is %s',
  (state) => {
    sessionStorage.removeItem(journal);
    retainAgentDraftOwner('owner');
    saveAgentDraft('owner', 'agt_1', { content: text, attachments: [], revision: 'follow-up' });
    const h = fixture();
    const firstMessage = {
      purpose: 'task',
      state,
      queuedAt: queued.accepted_at!,
      turnSequence: 1,
    } as const;
    const conversation = conversationFromTranscript({
      ...AGENT_TRANSCRIPT,
      turns: [{ ...AGENT_TRANSCRIPT.turns[0]!, turnSequence: 10 }],
    });
    render(<h.Host environmentReady firstMessage={firstMessage} conversation={conversation} />);

    expect(screen.getByText('The repository is ready.')).toBeVisible();
    const composer = screen.getByRole('textbox', { name: 'Message' });
    expect(composer).toHaveValue(text);
    expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
    fireEvent.keyDown(composer, { key: 'Enter', ctrlKey: true });
    expect(h.create).not.toHaveBeenCalled();
    expect(h.send).not.toHaveBeenCalled();
  },
);

it('dismisses a first message failure without removing the history recovery action', async () => {
  sessionStorage.removeItem(journal);
  const h = fixture();
  const firstMessage = { purpose: 'task', state: 'failed', queuedAt: queued.accepted_at! } as const;
  const reopen = () =>
    render(<h.Host environmentReady firstMessage={firstMessage} history="unavailable" />);
  const view = reopen();
  expect(screen.getByText('First message failed')).toBeVisible();
  await userEvent.click(screen.getByRole('button', { name: 'Dismiss first message failure' }));
  expect(screen.queryByText('First message failed')).not.toBeInTheDocument();
  expect(screen.getByRole('textbox', { name: 'Message' })).toHaveFocus();
  await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
  expect(h.reload).toHaveBeenCalledOnce();
  view.unmount();
  reopen();
  expect(screen.queryByText('First message failed')).not.toBeInTheDocument();
  expect(h.create).not.toHaveBeenCalled();
  expect(h.send).not.toHaveBeenCalled();
});

it('can retry unavailable history from preparation without repeating the first task', async () => {
  sessionStorage.removeItem(journal);
  retainAgentDraftOwner('owner');
  saveAgentDraft('owner', 'agt_1', { content: text, attachments: [], revision: 'follow-up' });
  const h = fixture();
  render(<h.Host environmentReady history="unavailable" />);
  const field = screen.getByRole('textbox', { name: 'Follow-up message' });
  expect(field).toHaveValue(text);
  expect(screen.getByRole('button', { name: 'Send' })).toBeDisabled();
  await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
  expect(h.reload).toHaveBeenCalledOnce();
  expect(field).toHaveValue(text);
  expect(h.create).not.toHaveBeenCalled();
  expect(h.send).not.toHaveBeenCalled();
});

it.each(['loading', undefined] as const)(
  'locks follow-ups when a queued first turn has only a recorded owner message (%s)',
  async (history) => {
    sessionStorage.removeItem(journal);
    const h = fixture();
    h.connection.mockResolvedValue({
      report: { owner: 'owner', ready: true, checked_at: queued.accepted_at!, services: [] },
      observedAt: 0,
      prepared: false,
    });
    const v2 = await harness().client.agentTransport!.open('agt_1');
    expect(v2).toBeDefined();
    const firstMessage = {
      purpose: 'task',
      state: 'queued',
      queuedAt: queued.accepted_at!,
      turnSequence: 1,
    } as const;
    const turn = AGENT_TRANSCRIPT.turns[0]!;
    const conversation = conversationFromTranscript({
      ...AGENT_TRANSCRIPT,
      turns: [
        {
          ...turn,
          turnSequence: 1,
          messages: turn.messages.filter(({ role }) => role === 'user'),
          agentMessages: [],
          outcome: { type: 'active' },
        },
      ],
    });
    render(
      <h.Host
        environmentReady
        firstMessage={firstMessage}
        conversation={conversation}
        history={history}
        v2={v2}
      />,
    );
    expect(screen.getByText('Inspect this repository.')).toBeVisible();
    await waitFor(() => expect(h.connection).toHaveBeenCalled());
    await act(async () => {});
    const composer = screen.getByRole('textbox', { name: 'Message' });
    fireEvent.change(composer, { target: { value: 'Keep this draft while the task is queued.' } });
    expect(screen.queryByRole('button', { name: 'Queue message' })).not.toBeInTheDocument();
    fireEvent.keyDown(composer, { key: 'Enter', ctrlKey: true });
    expect(h.send).not.toHaveBeenCalled();
    expect(h.create).not.toHaveBeenCalled();
  },
);
