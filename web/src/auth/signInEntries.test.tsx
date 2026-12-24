import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { SkillCatalogAuthorization } from '../agent/SkillCatalogAuthorization';
import { ServiceAuthorizationDialog } from '../profile/ServiceAuthorizationDialog';
import { ServicePage } from '../services/ServicePage';
import { currentSignIn } from '../state/signIn';
import { renderWithQueryClient as render } from '../test/query';
import { MetricsNotice } from '../usage/metrics/MetricsNotice';
import { AuthContextProvider } from './context';
import { SandboxCredentialSetup } from './SandboxCredentialSetup';
import { navigateToServiceAuthorization, startServiceAuthorization } from './serviceAuthorization';
import type { AuthProvider } from './types';

const STARTED_KEY = 'cma.auth.sign-in-started';

function memory(): Pick<Storage, 'getItem' | 'setItem' | 'clear'> {
  const records = new Map([['cma:draft', 'copied from the tab that opened the window']]);
  return {
    getItem: (key) => records.get(key) ?? null,
    setItem: (key, value) => void records.set(key, value),
    clear: () => records.clear(),
  };
}

function openedWindow() {
  const opened = {
    opener: {},
    sessionStorage: memory(),
    location: { href: '', replace: vi.fn() },
    close: vi.fn(),
  };
  vi.spyOn(window, 'open').mockReturnValue(opened as unknown as Window);
  return opened;
}

function answer(status: number, body: unknown = {}) {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json(body, { status })),
  );
}

// jsdom cannot follow a link.
const stay = (event: Event) => event.preventDefault();
beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  document.addEventListener('click', stay);
});
afterEach(() => {
  document.removeEventListener('click', stay);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it.each([
  [
    'the Event Gateway',
    () => {
      answer(401);
      render(<ServicePage service="event-gateway">{() => null}</ServicePage>);
      return screen.findByRole('link', { name: 'Sign in with NyxID' });
    },
  ],
  [
    'a usage report',
    async () => {
      const failure = {
        title: 'Your sign-in has expired',
        message: 'Sign in again.',
        denied: false,
        expired: false,
        signInRequired: true,
      };
      render(<MetricsNotice failure={failure} onRetry={vi.fn()} />);
      return screen.findByRole('link', { name: 'Sign in again' });
    },
  ],
  [
    'the Skills of an Agent',
    async () => {
      answer(503);
      vi.spyOn(console, 'warn').mockImplementation(() => {});
      render(<SkillCatalogAuthorization agentId="agent-a" owner="viewer-a" />);
      await userEvent.click(screen.getByRole('button', { name: 'Authorize Ornn access' }));
      return screen.findByRole('link', { name: 'sign in again' });
    },
  ],
])('marks a sign-in that starts from %s in this tab', async (_, open) => {
  const link = await open();
  const signIn = currentSignIn();
  await userEvent.click(link);
  expect(currentSignIn()).not.toBe(signIn);
  expect(sessionStorage.getItem(STARTED_KEY)).toBe('1');
});

it('opens a tab for the service authorization that knows of the sign-in and has no other record', async () => {
  answer(401);
  const opened = openedWindow();
  render(<ServiceAuthorizationDialog owner="viewer-a" onClose={vi.fn()} />);
  const link = await screen.findByRole<HTMLAnchorElement>('link', { name: 'Sign in again' });
  const signIn = currentSignIn();
  await userEvent.click(link);
  expect(opened.location.href).toBe(link.href);
  expect(opened.opener).toBeNull();
  expect(opened.sessionStorage.getItem(STARTED_KEY)).toBe('1');
  expect(opened.sessionStorage.getItem('cma:draft')).toBeNull();
  expect(sessionStorage.getItem(STARTED_KEY)).toBeNull();
  expect(currentSignIn()).not.toBe(signIn);
});

it('opens the sign-in also when the browser refuses storage', async () => {
  answer(401);
  const opened = openedWindow();
  Object.defineProperty(opened, 'sessionStorage', {
    get: () => {
      throw new DOMException('Storage is not available', 'SecurityError');
    },
  });
  render(<ServiceAuthorizationDialog owner="viewer-a" onClose={vi.fn()} />);
  const link = await screen.findByRole<HTMLAnchorElement>('link', { name: 'Sign in again' });
  await userEvent.click(link);
  expect(opened.location.href).toBe(link.href);
});

it('leaves the tab to the link when the browser blocks the window', async () => {
  answer(401);
  vi.spyOn(window, 'open').mockReturnValue(null);
  document.removeEventListener('click', stay);
  const followed = vi.fn((event: Event) => {
    expect(event.defaultPrevented).toBe(false);
    event.preventDefault();
  });
  document.addEventListener('click', followed);
  try {
    render(<ServiceAuthorizationDialog owner="viewer-a" onClose={vi.fn()} />);
    const link = await screen.findByRole('link', { name: 'Sign in again' });
    const signIn = currentSignIn();
    await userEvent.click(link);
    expect(followed).toHaveBeenCalledOnce();
    expect(currentSignIn()).not.toBe(signIn);
  } finally {
    document.removeEventListener('click', followed);
  }
});

const provider: AuthProvider = {
  current: async () => ({
    status: 'authenticated',
    user: { id: 'viewer-a', handle: 'viewer', capabilities: [], visitor: false },
  }),
  signIn: vi.fn(),
  signOut: vi.fn(),
};

it('marks the window that renews the Sandbox credential, and the check that follows', async () => {
  answer(200, { authenticated: true, subject: 'viewer-a', visitor: false, capabilities: [] });
  const opened = openedWindow();
  const checked = vi.fn();
  render(
    <AuthContextProvider provider={provider}>
      <SandboxCredentialSetup expectedSubject="viewer-a" onChecked={checked} />
    </AuthContextProvider>,
  );
  const signIn = currentSignIn();
  await userEvent.click(await screen.findByRole('button', { name: 'Sign in to CMA' }));
  const started = currentSignIn();
  expect(started).not.toBe(signIn);
  expect(opened.sessionStorage.getItem(STARTED_KEY)).toBe('1');
  await userEvent.click(screen.getByRole('button', { name: 'Check signed-in account' }));
  await waitFor(() => expect(checked).toHaveBeenCalledWith('viewer-a'));
  expect(currentSignIn()).not.toBe(started);
});

it('marks the sign-in behind the link when the browser blocks the window', async () => {
  vi.spyOn(window, 'open').mockReturnValue(null);
  render(
    <AuthContextProvider provider={provider}>
      <SandboxCredentialSetup expectedSubject="viewer-a" onChecked={vi.fn()} />
    </AuthContextProvider>,
  );
  await userEvent.click(await screen.findByRole('button', { name: 'Sign in to CMA' }));
  const signIn = currentSignIn();
  await userEvent.click(screen.getByRole('link', { name: 'Open CMA sign-in' }));
  expect(currentSignIn()).not.toBe(signIn);
});

it('marks a window that goes to the consent, because its last page offers a sign-in', async () => {
  answer(200, { owner: 'viewer-a', hosted_url: 'https://provider.example/approve' });
  const opened = openedWindow();
  const signIn = currentSignIn();
  const destination = await startServiceAuthorization(
    { type: 'agent', id: 'agent-a' },
    'viewer-a',
    '/',
    new AbortController().signal,
  );
  navigateToServiceAuthorization(opened as unknown as Window, destination);
  expect(opened.location.replace).toHaveBeenCalledWith('https://provider.example/approve');
  expect(opened.sessionStorage.getItem(STARTED_KEY)).toBe('1');
  // The consent alone leaves the sign-in as it is.
  expect(currentSignIn()).toBe(signIn);
});
