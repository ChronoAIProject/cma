import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { AGENT_DETAIL } from '../test/agent';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { conversationFromTranscript } from './conversation';
import { controller } from './AgentSurface.fixture';
import { AgentSurface } from './AgentSurface';
import type { AgentController } from './controller';

afterEach(() => vi.useRealTimers());

it.each(['loading', 'unavailable'] as const)(
  'enables observed turn controls and queue actions while history is %s',
  async (history) => {
    const row = {
      responseId: 'queued',
      commandId: 'queued-command',
      revision: 1,
      input: 'Waiting input',
    };
    const queuedInputs = {
      items: [row],
      outcomes: [],
      managedCommandIds: new Set(['queued-command']),
      edit: vi.fn(),
      remove: vi.fn(),
      recover: vi.fn(),
      refresh: vi.fn(),
    };
    const controls = controller(
      {
        status: 'ready',
        detail: { ...AGENT_DETAIL, status: 'working' },
        workspace: workspaceFixture(),
        conversation: {
          ...conversationFromTranscript({ agentId: 'agt_1', throughSeq: 0, turns: [] }),
          activeRunId: '1',
          approvals: [{ id: 'live', reason: 'Write', message: 'Apply live change' }],
        },
        historyLoading: history === 'loading',
        historyUnavailable: history === 'unavailable',
      },
      undefined,
      { controlBaselineReady: true, queuedInputs },
    );
    const view = render(
      <AgentSurface
        agentId="agt_1"
        controller={controls}

        onNavigate={vi.fn()}
      />,
    );
    expect(await screen.findByRole('button', { name: 'Allow' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Stop response' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Remove queued message 1' })).toBeEnabled();
    fireEvent.click(screen.getByRole('button', { name: 'Allow' }));
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Stop response' }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Remove queued message 1' }));
    });
    expect(controls.approve).toHaveBeenCalledExactlyOnceWith('live', 'allow');
    expect(controls.interrupt).toHaveBeenCalledOnce();
    expect(queuedInputs.remove).toHaveBeenCalledExactlyOnceWith(row);
    view.rerender(
      <AgentSurface
        agentId="agt_1"
        controller={{ ...controls, controlBaselineReady: false }}

        onNavigate={vi.fn()}
      />,
    );
    expect(screen.getByRole('button', { name: 'Allow' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Stop response' })).toBeDisabled();
  },
);

const advance = (ms: number) => act(() => vi.advanceTimersByTime(ms));
const checkingHint = () => screen.queryByText('Checking Stop...');
const activity = () => screen.getByRole('region', { name: 'What the agent is working through' });

function checkingSurface() {
  vi.useFakeTimers();
  const interrupt = vi.fn();
  const onNavigate = vi.fn();
  const draw = (
    { toolPending = true, turn = '1', accessUncertain = false } = {},
    controls: Partial<AgentController> = {},
  ) => (
    <AgentSurface
      agentId={AGENT_DETAIL.id}
      viewerId="owner"
      accessUncertain={accessUncertain}
      onNavigate={onNavigate}
      controller={controller(
        {
          status: 'ready',
          detail: { ...AGENT_DETAIL, status: 'working' },
          workspace: workspaceFixture(),
          conversation: {
            ...conversationFromTranscript({ agentId: AGENT_DETAIL.id, throughSeq: 0, turns: [] }),
            activeRunId: turn,
            reasoning: [
              { id: 'reasoning', runId: turn, content: 'Checking the result', status: 'streaming' },
            ],
            toolCalls: [
              {
                id: 'read',
                runId: turn,
                title: 'Read result',
                status: toolPending ? 'running' : 'completed',
              },
            ],
          },
        },
        undefined,
        {
          interrupt,
          responseControls: 'checking',
          progressObservation: { sandbox: { ...sandboxFixture(), owner: 'owner' }, stale: false },
          ...controls,
        },
      )}
    />
  );
  return { ...render(draw()), draw, interrupt };
}

it.each([399, 400])('clears the Stop hint when the last tool ends at %i ms', (ms) => {
  const view = checkingSurface();
  const stop = screen.getByRole('button', { name: 'Stop response' });
  expect(stop).toBeDisabled();
  expect(stop).toHaveAccessibleDescription('Checking response controls…');
  expect(screen.getByText('Checking response controls…')).toHaveClass('sr-only');
  fireEvent.click(stop);
  fireEvent.keyDown(screen.getByRole('textbox', { name: 'Message' }), { key: 'Escape' });
  expect(view.interrupt).not.toHaveBeenCalled();
  advance(399);
  expect(checkingHint()).not.toBeInTheDocument();
  if (ms === 400) {
    advance(1);
    expect(within(activity()).getByRole('status')).toHaveTextContent('Checking Stop...');
    expect(screen.getAllByText('Checking Stop...')).toHaveLength(1);
  }
  view.rerender(view.draw({ toolPending: false }));
  expect(within(activity()).getByRole('status')).toHaveTextContent('Waiting for more activity');
  expect(checkingHint()).not.toBeInTheDocument();
  advance(400);
  expect(checkingHint()).not.toBeInTheDocument();
  expect(stop).toHaveAccessibleDescription('Checking response controls…');
});

it('restarts the Stop hint delay across three short checks and a replacement turn', () => {
  const view = checkingSurface();
  const composer = screen.getByRole('textbox', { name: 'Message' });
  for (let attempt = 0; attempt < 3; attempt++) {
    advance(200);
    expect(checkingHint()).not.toBeInTheDocument();
    view.rerender(view.draw({}, { responseControls: 'available' }));
    expect(screen.getByRole('button', { name: 'Stop response' })).toBeEnabled();
    view.rerender(view.draw());
  }
  advance(399);
  view.rerender(view.draw({ turn: '2' }));
  advance(399);
  expect(checkingHint()).not.toBeInTheDocument();
  advance(1);
  expect(checkingHint()).toBeInTheDocument();
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
  view.rerender(view.draw({ turn: '2' }, { stopRequest: 'checking-request' }));
  expect(checkingHint()).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Stop response' })).toHaveAccessibleDescription(
    'Checking Stop request…',
  );
  advance(400);
  expect(checkingHint()).not.toBeInTheDocument();
  view.rerender(view.draw({ turn: '2' }));
  advance(400);
  expect(checkingHint()).toBeInTheDocument();
  view.rerender(view.draw({ turn: '2', accessUncertain: true }));
  expect(checkingHint()).not.toBeInTheDocument();
  view.rerender(view.draw({ turn: '2' }));
  advance(399);
  view.unmount();
  advance(400);
  expect(checkingHint()).not.toBeInTheDocument();
});
