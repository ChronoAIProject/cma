import { act, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { SessionSettings } from './SessionSettings';

it('loads composer settings independently of optional creation provenance', async () => {
  const readAgentProvenance = vi.fn().mockRejectedValue(new Error('Denied'));
  const settings = {
    model: 'gpt-6',
    reasoning_effort: 'high',
    permission_mode: 'autonomous',
  } as const;
  let resolveCancelled!: (value: typeof settings) => void;
  const readAgentSettings = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<typeof settings>((resolve) => {
          resolveCancelled = resolve;
        }),
    )
    .mockResolvedValue(settings);
  const client = agentClient({
    readAgentProvenance,
    readAgentSettings,
    updateAgentSettings: vi.fn(),
  });
  const draw = (open: boolean) => (
    <CmaClientProvider client={client}>
      <SessionSettings agentId={AGENT_DETAIL.id} active={open} runtimeReady />
    </CmaClientProvider>
  );
  const view = render(draw(false));
  expect(readAgentSettings).not.toHaveBeenCalled();
  view.rerender(draw(true));
  await waitFor(() => expect(readAgentSettings).toHaveBeenCalledOnce());
  view.rerender(draw(false));
  expect(readAgentSettings.mock.calls[0]?.[1].signal.aborted).toBe(true);
  await act(async () => resolveCancelled(settings));
  expect(screen.queryByText('gpt-6 High')).not.toBeInTheDocument();
  view.rerender(draw(true));
  expect(
    await screen.findByRole('button', { name: /^Model and reasoning effort:/ }),
  ).toHaveTextContent('gpt-6 High');
  expect(readAgentSettings).toHaveBeenCalledTimes(2);
  expect(readAgentProvenance).not.toHaveBeenCalled();
});
