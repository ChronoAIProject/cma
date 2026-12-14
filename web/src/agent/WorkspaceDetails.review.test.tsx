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
  const context = screen.getByRole('button', { name: 'Context usage' });
  const tokens = screen.getByRole('button', { name: 'Turn token usage' });
  expect(context).not.toHaveAttribute('title');
  expect(tokens).not.toHaveAttribute('title');
  expect(context).toHaveAccessibleDescription(
    /21,264 \/ 258,400 \(8%\).*Latest context usage reported by the model provider/,
  );
  expect(tokens).toHaveAccessibleDescription(
    /This turn.*63,218 input · 256 output.*Cache split unknown.*Usage from the model calls in this turn/,
  );
  expect(tokens).toHaveAccessibleDescription(
    /Agent total.*186,625 tokens · 186,070 input · 555 output · Cache split unknown.*Input and output reported across all model calls for this Agent.*Each call may include earlier context again/,
  );
  expect(tokens).toHaveAccessibleDescription(
    /Provider-reported input may include cache reads. Billed usage is unavailable here/,
  );
  await user.hover(context);
  expect(screen.getByRole('tooltip')).toHaveTextContent('21,264 / 258,400 (8%)');
  await user.hover(tokens);
  expect(screen.getByRole('tooltip')).toHaveTextContent('63,218 input · 256 output');
  expect(screen.getByRole('tooltip')).toHaveTextContent('186,625 tokens');
});
