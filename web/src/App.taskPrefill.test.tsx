import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { StrictMode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { App } from './App';
import { CmaClientProvider } from './api/context';
import { AuthContextProvider } from './auth/context';
import { tabCleanup } from './tabCleanup';
import { signInPath } from './auth/nyxid';
import type { AuthProvider } from './auth/types';
import { taskDraftStorageKey } from './create/taskDraft';
import { lifecycleStorageKey } from './create/lifecycleIntentStorage';
import { prepareHistoryDocument } from './routing/historyDocument';
import { discardTaskPrefill } from './routing/taskPrefill';
import { agentClient } from './test/agent';
import { creationClient } from './test/creation';
import { identity } from './test/taskHomeTestSupport';

const owner = 'prefill-owner';
const text = '<img src=x onerror=alert(1)> [paper](https://example.org/paper) + 100%';
const returnTo =
  '/agent-manager?prefill=' +
  encodeURIComponent(text).replaceAll('(', '%28').replaceAll(')', '%29');

beforeEach(() => {
  vi.stubEnv('VITE_TASK_HOME_PREFILL_ENABLED', 'true');
  vi.stubGlobal('navigation', { currentEntry: { index: 2 } });
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
});

afterEach(() => {
  cleanup();
  discardTaskPrefill();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  sessionStorage.clear();
  history.replaceState(null, '', '/');
});

function open(target: string) {
  history.replaceState(null, '', target);
  expect(prepareHistoryDocument()).toBe(true);
}

function renderApp(provider: AuthProvider, client = agentClient()) {
  return render(
    <StrictMode>
      <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
        <CmaClientProvider client={client} creation={creationClient()}>
          <App />
        </CmaClientProvider>
      </AuthContextProvider>
    </StrictMode>,
  );
}

it('carries prefill through explicit sign-in and drops it after the first editable Home', async () => {
  const signIn = vi.fn<NonNullable<AuthProvider['signIn']>>().mockResolvedValue(undefined);
  open(returnTo);
  const anonymous = renderApp({
    ...identity(owner),
    current: async () => ({ status: 'anonymous' }),
    signIn,
  });

  const start = await screen.findByRole('button', { name: 'Get Started' });
  expect(location.search).toBe('');
  expect(signIn).not.toHaveBeenCalled();
  expect(screen.queryByLabelText('Your task')).not.toBeInTheDocument();
  fireEvent.click(start);
  await waitFor(() => expect(signIn).toHaveBeenCalledOnce());
  const login = new URL(signInPath(signIn.mock.calls[0]?.[0]), location.origin);
  expect(login.searchParams.get('return_to')).toBe(returnTo);

  anonymous.unmount();
  window.dispatchEvent(new Event('pagehide'));
  open(login.searchParams.get('return_to') ?? '/');
  const create = vi.fn();
  const app = renderApp(identity(owner), agentClient({ createAgentLifecycle: create }));

  const composer = await screen.findByLabelText('Your task');
  expect(composer).toHaveValue(text);
  expect(app.container.querySelector('img[src="x"]')).toBeNull();
  expect(screen.queryByRole('link', { name: 'paper' })).not.toBeInTheDocument();
  expect(create).not.toHaveBeenCalled();
  expect(location.search).toBe('');
  expect(sessionStorage.getItem(taskDraftStorageKey(owner))).toBeNull();

  app.unmount();
  renderApp(identity(owner));
  expect(await screen.findByLabelText('Your task')).toHaveValue('');
});

it('drops a pending prefill on traversal away, even if the sign-in screen remains mounted', async () => {
  const signIn = vi.fn<NonNullable<AuthProvider['signIn']>>().mockResolvedValue(undefined);
  open(returnTo);
  renderApp({ ...identity(owner), current: async () => ({ status: 'anonymous' }), signIn });
  const start = await screen.findByRole('button', { name: 'Get Started' });
  await act(async () => window.dispatchEvent(new PopStateEvent('popstate')));
  fireEvent.click(start);
  await waitFor(() => expect(signIn.mock.calls[0]?.[0]).toBe('/agent-manager'));
});

it('keeps a pending creation authoritative', async () => {
  sessionStorage.setItem(
    lifecycleStorageKey(owner),
    JSON.stringify({
      version: 1,
      intent: { key: 'pending', body: { name: 'Existing task', initial_message: 'Retained' } },
    }),
  );
  open(returnTo);
  renderApp(identity(owner));
  expect(await screen.findByRole('region', { name: 'Original request' })).toHaveTextContent(
    'Retained',
  );
  expect(screen.queryByLabelText('Your task')).not.toBeInTheDocument();
  expect(sessionStorage.getItem(taskDraftStorageKey(owner))).toBeNull();
});

it('waits for legal consent before seeding an eligible draft', async () => {
  const provider = identity(owner);
  const legalTerms = {
    version: 'fixture-v1',
    termsUrl: 'https://legal.example.test/terms',
    privacyUrl: 'https://legal.example.test/privacy',
  };
  const receipt = {
    version: legalTerms.version,
    terms_url: legalTerms.termsUrl,
    privacy_url: legalTerms.privacyUrl,
    accepted_at: null,
  };
  const client = agentClient({
    legalConsent: {
      status: async () => receipt,
      accept: async () => ({ ...receipt, accepted_at: '2026-01-01T00:00:00Z' }),
    },
  });
  open(returnTo);
  renderApp(
    {
      ...provider,
      current: async () => {
        const state = await provider.current();
        return state.status === 'authenticated'
          ? { ...state, user: { ...state.user, legalTerms } }
          : state;
      },
    },
    client,
  );

  const accept = await screen.findByRole('button', { name: 'Accept and continue' });
  expect(screen.queryByDisplayValue(text)).not.toBeInTheDocument();
  fireEvent.click(accept);
  expect(await screen.findByDisplayValue(text)).toBeInTheDocument();
  expect(sessionStorage.getItem(taskDraftStorageKey(owner))).toBeNull();
});
