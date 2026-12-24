import { act, fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AGENT_DETAIL } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import { conversationFromTranscript } from './conversation';
import { controller } from './AgentSurface.fixture';
import { AgentSurface } from './AgentSurface';
import { noInput, stopUnavailable } from './live';
import type { InputMessage } from './live/input';

it.each(['loading', 'unavailable'] as const)(
  'enables observed turn controls and queue actions while history is %s',
  async (history) => {
    const waiting: InputMessage = {
      id: 'queued-command',
      text: 'Waiting input',
      delivery: {
        phase: 'accepted',
        commandId: 'queued-command',
        waiting: { responseId: 'queued', revision: 1, place: 0 },
      },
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
      { controlBaselineReady: true, input: { ...noInput, messages: [waiting] } },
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
    expect(controls.messages.change).toHaveBeenCalledExactlyOnceWith('queued-command', {
      revision: 1,
    });
    view.rerender(
      <AgentSurface
        agentId="agt_1"
        controller={{
          ...controls,
          controlBaselineReady: false,
          stop: stopUnavailable('checking'),
        }}

        onNavigate={vi.fn()}
      />,
    );
    expect(screen.getByRole('button', { name: 'Allow' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Stop response' })).toBeDisabled();
  },
);
