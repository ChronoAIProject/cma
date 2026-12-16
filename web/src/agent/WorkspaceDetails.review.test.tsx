import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { agentClient, AGENT_USAGE } from '../test/agent';
import { SessionSettings } from './SessionSettings';
it('exposes exact context and token details from their separate composer buttons', async () => {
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
  const user = userEvent.setup();
  await screen.findByRole('button', { name: /^Model and reasoning effort:/ });
  const context = screen.getByRole('button', { name: 'Context usage: 8%' });
  expect(context).not.toHaveAttribute('title');
  expect(context).toHaveAccessibleDescription(/21,264 \/ 258,400 \(8%\)/);
  expect(context).toHaveAccessibleDescription(
    /This turn.*63,218 input · 256 output.*Cache split unknown/,
  );
  expect(context).toHaveAccessibleDescription(
    /Agent total.*186,625 tokens · 186,070 input · 555 output · Cache split unknown/,
  );
  await user.hover(context);
  const popover = screen.getByRole('dialog', { name: 'Composer usage' });
  expect(popover).toHaveTextContent('21,264 / 258,400 (8%)');
  expect(popover).toHaveTextContent('63,218 input · 256 output');
  expect(popover).toHaveTextContent('186,625 tokens');
});
