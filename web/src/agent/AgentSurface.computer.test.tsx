import '../test/connectedAccounts';
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../test/agent';
import { CmaClientProvider } from '../api/context';
import { workspaceFixture } from '../test/hierarchy';
import { conversationFromTranscript, type ConversationState } from './conversation';
import { AgentSurface } from './AgentSurface';
import { controller } from './AgentSurface.fixture';
import { AgentComputerObservation } from './environment/observation';

vi.mock('@novnc/novnc', () => ({
  default: class extends EventTarget {
    disconnect() {}
  },
}));

it('routes desktop access through the common computer panel while preserving the conversation', async () => {
  const client = agentClient();
  const openComputer = vi.fn();
  const openFiles = vi.fn();
  const openOperations = vi.fn();
  const observation = new AgentComputerObservation(
    { client, subject: 'owner', agentId: 'agt_1' },
    openOperations,
  );
  const conversation = {
    ...conversationFromTranscript(AGENT_TRANSCRIPT),
    toolCalls: [
      {
        id: 'command',
        kind: 'execute',
        title: 'pwd',
        status: 'completed',
        output: { text: '/home/cma', truncated: false },
      },
    ] satisfies ConversationState['toolCalls'],
  };
  const draw = (desktop: boolean | undefined, accessUncertain = false) => (
    <CmaClientProvider client={client}>
      <AgentSurface
        agentId="agt_1"
        accessUncertain={accessUncertain}
        controller={controller({
          status: 'ready',
          detail: { ...AGENT_DETAIL, desktop },
          workspace: workspaceFixture(),
          conversation,
        })}
        accessAuthorized
        onFilesOpenChange={openComputer}
        onOpenFiles={openFiles}
        computerObservation={observation}
        onNavigate={vi.fn()}
      />
    </CmaClientProvider>
  );
  const view = render(draw(true));
  const input = screen.getByRole('textbox', { name: 'Message' });
  const history = screen.getByText('The repository is ready.');
  fireEvent.change(input, { target: { value: 'Open a terminal on the desktop' } });
  expect(screen.queryByRole('region', { name: 'Machine desktop' })).not.toBeInTheDocument();
  const desktop = screen.getByRole('button', { name: 'Show Agent computer' });
  fireEvent.click(desktop);
  expect(openComputer).toHaveBeenCalledWith(true, desktop);
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(input);
  expect(input).toHaveValue('Open a terminal on the desktop');
  expect(screen.getByText('The repository is ready.')).toBe(history);
  view.rerender(draw(true, true));
  expect(screen.queryByRole('region', { name: 'Machine desktop' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /machine desktop/ })).not.toBeInTheDocument();
  for (const desktop of [false, undefined]) {
    view.rerender(draw(desktop));
    expect(
      screen.queryByRole('button', { name: /Show Agent computer|Hide Agent computer/ }),
    ).not.toBeInTheDocument();
  }
  const files = screen.getByRole('button', { name: 'Show Agent files' });
  const terminal = screen.getByRole('button', { name: 'Terminal output' });
  fireEvent.click(files);
  fireEvent.click(terminal);
  expect(openFiles).toHaveBeenCalledWith(files);
  expect(openOperations).toHaveBeenCalledWith(terminal);
  expect(input).toHaveValue('Open a terminal on the desktop');
  expect(screen.queryByRole('region', { name: 'Machine desktop' })).not.toBeInTheDocument();
});
