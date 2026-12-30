import type { AnswerDeliverables as Deliveries } from '@cma/client';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AuthContextProvider } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthProvider, AuthState } from '../auth/types';
import { QueryIdentityProvider } from '../data/QueryIdentityProvider';
import { AnswerDeliverables } from './AnswerDeliverables';
import { AnswerDeliveryContext } from './answerDeliveries';
import { deferred } from './AgentSurface.optimistic.fixture';

it('keeps a mounted delivery list pending when focus interrupts its read', async () => {
  const signedIn: AuthState = {
    status: 'authenticated',
    user: { id: 'alice', handle: 'Fixture', capabilities: [], visitor: false },
  };
  const pending = deferred<AuthState>();
  const current = vi.fn().mockResolvedValueOnce(signedIn).mockReturnValueOnce(pending.promise);
  const provider: AuthProvider = { current, signIn: async () => {}, signOut: async () => {} };
  const delayed = deferred<Deliveries>();
  const result: Deliveries = {
    agent_id: 'agt_1',
    answer_id: 'event:5',
    turn_sequence: 1,
    items: [],
  };
  const answerDeliverables = vi.fn().mockReturnValueOnce(delayed.promise).mockResolvedValue(result);
  render(
    <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
      <QueryIdentityProvider epoch={0}>
        <AnswerDeliveryContext.Provider
          value={{
            agentId: 'agt_1',
            viewerId: 'alice',
            client: {
              answerDeliverables,
              readAnswerDeliverable: vi.fn(),
              downloadAnswerDeliverable: vi.fn(),
            },
          }}
        >
          <AnswerDeliverables answerId="event:5" references={1} />
        </AnswerDeliveryContext.Provider>
      </QueryIdentityProvider>
    </AuthContextProvider>,
  );
  await waitFor(() => expect(answerDeliverables).toHaveBeenCalledTimes(1));
  await act(async () => fireEvent.focus(window));
  expect(current).toHaveBeenCalledTimes(2);
  expect(screen.getByText('Checking answer deliveries…')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Retry deliveries' })).toBeNull();
  expect(answerDeliverables).toHaveBeenCalledTimes(1);
  await act(async () => pending.resolve(signedIn));
  await waitFor(() => expect(answerDeliverables).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(screen.queryByText('Checking answer deliveries…')).toBeNull());
  await act(async () => delayed.resolve(result));
  expect(screen.queryByRole('button', { name: 'Retry deliveries' })).toBeNull();
});
