import { act, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { App } from './App';
import { CmaClientProvider } from './api/context';
import { AuthContextProvider } from './auth/context';
import { tabCleanup } from './tabCleanup';
import type { AuthProvider, AuthState } from './auth/types';
import { gatewayPortalModule } from './services/GatewayPortalRoute';
import { agentClient } from './test/agent';
import './test/connectedAccounts';

const events = vi.hoisted(() => [] as string[]);
vi.mock('./services/EventGatewayPortal', async (importOriginal) => {
  events.push('Gateway module import');
  return importOriginal();
});

afterEach(() => {
  vi.unstubAllGlobals();
  window.history.replaceState({}, '', '/');
});

it('loads Gateway code during a held account check, gates its reads, and defers it on other routes (#5833)', async () => {
  let answerIdentity!: (state: AuthState) => void;
  const provider: AuthProvider = {
    current: vi.fn(
      () =>
        new Promise<AuthState>((resolve) => {
          answerIdentity = resolve;
        }),
    ),
    signIn: async () => {},
    signOut: async () => {},
  };
  let answerGateway!: (response: Response) => void;
  const fetcher = vi.fn((url: string) => {
    if (url.endsWith('/auth/session')) {
      events.push('Gateway session request');
      return new Promise<Response>((resolve) => {
        answerGateway = resolve;
      });
    }
    if (url.endsWith('/v1/channels')) {
      events.push('Gateway channels request');
      return Promise.resolve(Response.json({ items: [] }));
    }
    throw new Error('Unexpected request: ' + url);
  });
  vi.stubGlobal('fetch', fetcher);
  const show = () =>
    render(
      <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
        <CmaClientProvider client={agentClient()}>
          <App />
        </CmaClientProvider>
      </AuthContextProvider>,
    );

  for (const route of ['/', '/agent-manager']) {
    window.history.replaceState({}, '', route);
    const mounted = show();
    await act(async () => {});
    expect(events).toEqual([]);
    expect(gatewayPortalModule.isLoaded()).toBe(false);
    await act(async () => answerIdentity({ status: 'anonymous' }));
    expect(events).toEqual([]);
    expect(fetcher).not.toHaveBeenCalled();
    mounted.unmount();
  }

  window.history.replaceState({}, '', '/event-gateway');
  show();
  await waitFor(() => expect(events).toEqual(['Gateway module import']));
  await act(async () => vi.dynamicImportSettled());
  expect(gatewayPortalModule.isLoaded()).toBe(true);
  expect(fetcher).not.toHaveBeenCalled();
  expect(screen.queryByRole('region', { name: 'Channels' })).not.toBeInTheDocument();

  await act(async () => {
    events.push('Account identity resolved');
    answerIdentity({
      status: 'authenticated',
      user: {
        id: 'mock-subject',
        handle: 'Owner',
        visitor: false,
        capabilities: ['use_own_sandboxes'],
      },
    });
  });
  await waitFor(() =>
    expect(events).toEqual([
      'Gateway module import',
      'Account identity resolved',
      'Gateway session request',
    ]),
  );
  expect(screen.queryByRole('region', { name: 'Channels' })).not.toBeInTheDocument();

  await act(async () => {
    events.push('Gateway session resolved');
    answerGateway(
      Response.json({
        authenticated: true,
        subject: 'mock-subject',
        permissions: ['cma-eg:admin'],
        expires_at: Math.floor(Date.now() / 1000) + 3600,
      }),
    );
  });
  await screen.findByRole('region', { name: 'Channels' });
  expect(events).toEqual([
    'Gateway module import',
    'Account identity resolved',
    'Gateway session request',
    'Gateway session resolved',
    'Gateway channels request',
  ]);
});
