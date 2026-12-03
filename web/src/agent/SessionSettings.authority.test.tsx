import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { AgentSettingsView, CmaWebClient } from '../api/client';
import { CmaClientProvider } from '../api/context';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../data/queryIdentity';
import { agentClient } from '../test/agent';
import { SessionSettings } from './SessionSettings';

const defaults = {
  model: 'gpt-6',
  reasoning_effort: 'high',
  permission_mode: 'autonomous',
} as const;
const updated = { ...defaults, permission_mode: 'guarded' } as const;

async function pendingWrite() {
  let finish!: (view: AgentSettingsView) => void;
  const update = vi.fn<NonNullable<CmaWebClient['updateAgentSettings']>>().mockImplementation(
    () =>
      new Promise<AgentSettingsView>((resolve) => {
        finish = resolve;
      }),
  );
  const client = agentClient({
    readAgentSettings: async () => defaults,
    updateAgentSettings: update,
    readAgentModels: async () => [{ id: 'gpt-6', label: 'GPT-6', available: true }],
  });
  const draw = ({ ready = true, epoch = 0, active = true, agentId = 'agent-one' } = {}) => (
    <QueryAuthorityEpoch value={epoch}>
      <QueryIdentityReady value={ready}>
        <CmaClientProvider client={client}>
          <SessionSettings agentId={agentId} viewerId="viewer-one" active={active} runtimeReady />
        </CmaClientProvider>
      </QueryIdentityReady>
    </QueryAuthorityEpoch>
  );
  const view = render(draw());
  fireEvent.click(await screen.findByRole('button', { name: /^Agent settings:/ }));
  fireEvent.click(screen.getByRole('button', { name: 'Permission mode' }));
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Guarded' }));
  fireEvent.click(screen.getByRole('button', { name: 'Apply settings' }));
  await waitFor(() => expect(update).toHaveBeenCalledOnce());
  const signal = update.mock.calls[0]![2].signal;
  if (!signal) throw new Error('The admitted write has no cancellation signal.');
  return { draw, view, signal, update, finish };
}

it('settles an admitted settings write through a same-owner read refresh', async () => {
  const { draw, view, signal, update, finish } = await pendingWrite();
  view.rerender(draw({ ready: false }));
  expect(signal.aborted).toBe(false);
  expect(screen.getByRole('button', { name: 'Applying settings…' })).toBeDisabled();
  await act(async () => finish(updated));
  expect(await screen.findByText('Settings applied to this Agent.')).toBeVisible();
  view.rerender(draw());
  expect(update).toHaveBeenCalledOnce();
});

it.each([{ epoch: 1 }, { active: false }, { agentId: 'another-agent' }])(
  'cancels an admitted settings write when its authority changes to %j',
  async (change) => {
    const { draw, view, signal, update, finish } = await pendingWrite();
    view.rerender(draw(change));
    expect(signal.aborted).toBe(true);
    await act(async () => finish(updated));
    expect(screen.queryByText('Settings applied to this Agent.')).not.toBeInTheDocument();
    expect(update).toHaveBeenCalledOnce();
  },
);
