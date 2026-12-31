import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { AuthContextProvider, useAuth } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthProvider, AuthState } from '../auth/types';
import { AgentShareAccept } from './AgentShareAccept';

const signedIn = (id: string): AuthState => ({
  status: 'authenticated',
  user: { id, handle: id, capabilities: [], visitor: false },
});

afterEach(() => {
  cleanup();
  sessionStorage.clear();
  localStorage.clear();
  window.history.replaceState(null, '', '/');
});

it('does not use a pending link from the first sign-in after a verified account change', async () => {
  const shareId = 'fixture-share';
  const token = 'a'.repeat(64);
  window.history.replaceState(null, '', '/agent-manager/share/' + shareId + '#' + token);
  let identity: AuthState = { status: 'anonymous' };
  const provider: AuthProvider = {
    current: async () => identity,
    signIn: async () => {
      identity = signedIn('first');
    },
    signOut: async () => {},
  };
  const fetch = vi.fn(async () => Response.json({ detail: 'Fixture refused' }, { status: 403 }));
  const client = createClient({ baseUrl: 'https://cma.example', fetch });
  const onAccepted = vi.fn();
  let auth!: ReturnType<typeof useAuth>;
  function Reader({ open }: { open: boolean }) {
    auth = useAuth();
    const owner = auth.state.status === 'authenticated' ? auth.state.user.id : undefined;
    return open && owner ? (
      <AgentShareAccept client={client} shareId={shareId} owner={owner} onAccepted={onAccepted} />
    ) : (
      <p>{owner ?? auth.state.status}</p>
    );
  }
  const view = (open: boolean) => (
    <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
      <Reader open={open} />
    </AuthContextProvider>
  );
  const app = render(view(false));
  await screen.findByText('anonymous');
  await act(() => auth.signIn());
  await screen.findByText('first');
  expect(window.location.hash).toBe('');

  identity = signedIn('second');
  await act(async () => auth.retry());
  await screen.findByText('second');
  app.rerender(view(true));
  await screen.findByRole('alert');
  expect(fetch.mock.calls.length).toBe(0);
  expect(onAccepted).not.toHaveBeenCalled();
});
