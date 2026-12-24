import '../test/connectedAccounts';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { lifecycleRecoveryKey } from '../create/lifecycleIntentStorage';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import { ActiveAgentSurface } from './ActiveAgentSurface';
import { AgentSurface } from './AgentSurface';
import { controller } from './AgentSurface.fixture';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { conversationFromTranscript } from './conversation';

vi.mock('./ActiveAgentSurface', { spy: true });

beforeEach(() => {
  sessionStorage.clear();
  vi.clearAllMocks();
});

const detail = {
  ...AGENT_DETAIL,
  title: 'Private preparing task',
  status: 'starting' as const,
  firstMessage: {
    purpose: 'task' as const,
    state: 'queued' as const,
    queuedAt: AGENT_DETAIL.createdAt,
  },
};
const ready = {
  status: 'ready' as const,
  detail,
  workspace: workspaceFixture(),
  conversation: conversationFromTranscript({ ...AGENT_TRANSCRIPT, turns: [] }),
};
const gates = [
  { accessUncertain: true, accessAuthorized: true },
  { accessUncertain: true, accessAuthorized: false },
  { accessUncertain: false, accessAuthorized: false },
  { accessUncertain: false, accessAuthorized: undefined },
];

function fixture(retained = false) {
  if (retained)
    sessionStorage.setItem(
      lifecycleRecoveryKey({ owner: 'owner' }, { agentId: detail.id, operationId: 'setup-one' }),
      JSON.stringify({
        version: 1,
        intent: {
          key: 'request-one',
          body: { name: 'Private preparing task', initial_message: 'Private original request' },
          receipt: { id: 'setup-one' },
          agentId: detail.id,
        },
      }),
    );
  const client = agentClient({ readAgentLifecycle: () => new Promise(() => {}) });
  const model = controller(ready);
  const draw = (overrides: Partial<AgentSurfaceProps> = {}) => {
    const props = {
      agentId: detail.id,
      viewerId: 'owner',
      lifecycleClient: client,
      accessAuthorized: true,
      controller: model,

      onNavigate: vi.fn(),
      ...overrides,
    };
    return (
      <CmaClientProvider client={client}>
        <AgentSurface key={props.agentId} {...props} />
      </CmaClientProvider>
    );
  };
  return { draw, model };
}

function expectChecking(container: HTMLElement) {
  expect(
    screen.getByText('Checking setup access…', { selector: '.agent-preparation p' }),
  ).toBeVisible();
  expect(ActiveAgentSurface).not.toHaveBeenCalled();
  expect(container.querySelector('.conversation-empty, .agent-status-panel')).toBeNull();
  expect(screen.queryByText('We can’t confirm setup progress')).toBeNull();
  expect(screen.queryByRole('region', { name: 'Task preparation' })).toBeNull();
  expect(screen.queryByText('Private preparing task')).toBeNull();
  expect(screen.queryByText('Private original request')).toBeNull();
  expect(screen.queryByRole('textbox')).toBeNull();
}

it.each(gates)('holds a remounted Preparing Agent behind access verification: %j', async (gate) => {
  const h = fixture();
  const view = render(h.draw());
  expect(screen.getByRole('region', { name: 'Task preparation' })).toBeVisible();
  view.rerender(
    h.draw({
      agentId: 'completed-agent',
      controller: controller({
        ...ready,
        detail: { ...AGENT_DETAIL, id: 'completed-agent', status: 'paused' },
        conversation: conversationFromTranscript(AGENT_TRANSCRIPT),
      }),
    }),
  );
  expect(screen.getByText('The repository is ready.')).toBeVisible();
  vi.mocked(ActiveAgentSurface).mockClear();

  view.rerender(h.draw(gate));
  expectChecking(view.container);
  await act(async () => {});
  expectChecking(view.container);
  view.rerender(h.draw({ accessAuthorized: false }));
  expectChecking(view.container);
  view.rerender(h.draw());
  expect(screen.getByRole('region', { name: 'Task preparation' })).toBeVisible();
  expect(ActiveAgentSurface).not.toHaveBeenCalled();
  expect(h.model.messages.send).not.toHaveBeenCalled();
});

it.each(gates)(
  'hides retained request details on the first render with access pending: %j',
  (gate) => {
    const h = fixture(true);
    const view = render(h.draw(gate));
    expectChecking(view.container);
    view.rerender(h.draw());
    expect(screen.getByRole('region', { name: 'Original request' })).toHaveTextContent(
      'Private original request',
    );
    expect(ActiveAgentSurface).not.toHaveBeenCalled();
  },
);

it.each(['idle', 'loading'] as const)(
  'holds a retained task while detail is %s and the lifecycle read has not resolved',
  (status) => {
    const h = fixture(true);
    const loading = controller({ status });
    const view = render(h.draw({ controller: loading, accessAuthorized: false }));
    expectChecking(view.container);
    view.rerender(h.draw({ controller: loading }));
    expectChecking(view.container);
    view.rerender(h.draw());
    expect(screen.getByRole('region', { name: 'Task preparation' })).toBeVisible();
    expect(ActiveAgentSurface).not.toHaveBeenCalled();
  },
);

it('preserves open setup details and summary focus when the Agent detail arrives', () => {
  const h = fixture();
  const view = render(
    h.draw({
      accessAuthorized: false,
      controller: controller({ status: 'loading' }),
      openingSetupOperation: {
        id: 'setup-one',
        agent_id: detail.id,
        status: 'running',
        phase: 'agent_startup',
        events: [],
      },
    }),
  );
  const summary = screen.getByText('Setup details');
  const details = summary.closest('details')!;
  details.open = true;
  fireEvent(details, new Event('toggle'));
  summary.focus();
  expect(summary).toHaveFocus();

  view.rerender(h.draw());
  expect(screen.getByRole('heading', { name: detail.title })).toBeVisible();
  expect(screen.getByText('Setup details')).toBe(summary);
  expect(details).toHaveAttribute('open');
  expect(summary).toHaveFocus();
  expect(screen.getByRole('region', { name: 'Recorded setup progress' })).toBeVisible();
});

it('keeps checking through detail reloads after first seeing a starting Agent without a task receipt', () => {
  const h = fixture();
  const view = render(
    h.draw({
      accessAuthorized: false,
      controller: controller({ ...ready, detail: { ...detail, firstMessage: undefined } }),
    }),
  );
  expectChecking(view.container);
  view.rerender(h.draw({ accessAuthorized: false, controller: controller({ status: 'loading' }) }));
  expectChecking(view.container);
  view.rerender(h.draw({ accessUncertain: true }));
  expectChecking(view.container);
  view.rerender(h.draw());
  expect(screen.getByRole('region', { name: 'Task preparation' })).toBeVisible();
  expect(ActiveAgentSurface).not.toHaveBeenCalled();
});

it('withdraws private preparation details when personal access becomes pending without uncertainty', () => {
  const h = fixture(true);
  const view = render(h.draw());
  expect(screen.getByRole('region', { name: 'Original request' })).toBeVisible();
  view.rerender(h.draw({ accessAuthorized: false }));
  expectChecking(view.container);
});

it('releases the checking boundary for a definite load refusal', () => {
  const h = fixture(true);
  const view = render(h.draw({ accessUncertain: true }));
  view.rerender(
    h.draw({
      accessAuthorized: false,
      controller: controller({ status: 'error', message: 'Access refused' }),
    }),
  );
  expect(
    screen.queryByText('Checking setup access…', { selector: '.agent-preparation p' }),
  ).toBeNull();
  expect(screen.getByText('Access refused')).toBeVisible();
  expect(screen.queryByRole('region', { name: 'Task preparation' })).toBeNull();
});

it.each(['conversation', 'execution_observed', 'completed'] as const)(
  'keeps the conversation surface for actual task-start evidence: %s',
  (evidence) => {
    const h = fixture(true);
    render(
      h.draw({
        accessUncertain: true,
        controller: controller({
          ...ready,
          detail:
            evidence === 'conversation'
              ? detail
              : { ...detail, firstMessage: { ...detail.firstMessage, state: evidence } },
          conversation:
            evidence === 'conversation'
              ? conversationFromTranscript(AGENT_TRANSCRIPT)
              : ready.conversation,
        }),
      }),
    );
    expect(ActiveAgentSurface).toHaveBeenCalled();
    expect(
      screen.queryByText('Checking setup access…', { selector: '.agent-preparation p' }),
    ).toBeNull();
    expect(screen.queryByRole('region', { name: 'Task preparation' })).toBeNull();
  },
);
