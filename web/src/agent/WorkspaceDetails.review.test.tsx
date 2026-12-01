import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { agentClient, AGENT_DETAIL, AGENT_USAGE } from '../test/agent';
import { AgentDetails } from './Details';
import { SessionSettings } from './SessionSettings';
it('puts Sandbox identity, resources and key scope in Details and reads resources only while open', async () => {
  const readAgentResources = vi.fn(() => new Promise<never>(() => {}));
  const client = agentClient({ readAgentResources });
  const draw = (open: boolean) => (
    <CmaClientProvider client={client}>
      <AgentDetails
        detail={AGENT_DETAIL}
        open={open}
        availability={{ state: 'live', runtimeVersion: 'runtime' }}
      />
    </CmaClientProvider>
  );
  const view = render(draw(false));
  await act(async () => {});
  expect(readAgentResources).not.toHaveBeenCalled();
  view.rerender(draw(true));
  const machine = screen.getByRole('region', { name: 'Sandbox machine' });
  expect(within(machine).getByText(AGENT_DETAIL.sandbox.id)).toBeVisible();
  expect(within(machine).getByText('Agent key scope')).toBeVisible();
  expect(within(machine).getByText('github')).toBeVisible();
  await waitFor(() => expect(readAgentResources).toHaveBeenCalled());
});
it('shows the usage description in the expanded settings region', async () => {
  const client = agentClient({
    readAgentSettings: async () => ({
      model: 'gpt-6',
      reasoning_effort: 'high',
      permission_mode: 'autonomous',
    }),
    readAgentModels: async () => [{ id: 'gpt-6', label: 'GPT-6', available: true }],
    updateAgentSettings: vi.fn(),
  });
  render(
    <CmaClientProvider client={client}>
      <SessionSettings
        usage={{
          ...AGENT_USAGE,
          inputTokens: 186070,
          outputTokens: 555,
          contextUsed: 21264,
          contextWindow: 258400,
          currentTurn: { turnSequence: 3, inputTokens: 63218, outputTokens: 256 },
        }}
        agentId="agt_1"
        active
        runtimeReady
      />
    </CmaClientProvider>,
  );
  const chip = await screen.findByRole('button', { name: /^Agent settings:/ });
  const description =
    'Context: 21,264 / 258,400 (8%). Latest context usage reported by the model provider. ' +
    'Total tokens: 186,625 (186,070 input · 555 output · Cache split unknown). ' +
    'Input and output reported across all model calls for this Agent. Each call may include earlier context again. ' +
    'This turn: 63,218 input · 256 output · Cache split unknown. Usage from the model calls in this turn. ' +
    'Provider-reported input may include cache reads. Billed usage is unavailable here.';
  expect(chip).not.toHaveAttribute('title');
  expect(chip).toHaveAccessibleDescription(description);
  expect(screen.queryByRole('region', { name: 'Agent settings' })).not.toBeInTheDocument();
  await act(async () => fireEvent.click(chip));
  const panel = screen.getByRole('region', { name: 'Agent settings' });
  expect(within(panel).getByText(/^Total tokens: 186,625/)).toBeVisible();
  expect(within(panel).getByText(/^This turn: 63,218.*Cache split unknown/)).toBeVisible();
  expect(panel.querySelector(`[id="${chip.getAttribute('aria-describedby')}"]`)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Context usage' })).toBeNull();
});
