import { StrictMode } from 'react';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { AuthContextProvider } from '../auth/context';
import type { AuthState } from '../auth/types';
import { tabCleanup } from '../tabCleanup';
import { PUBLIC_PREVIEW, PUBLIC_USER, publicClient } from '../test/public';
import { createIntent, writeIntent } from './intent';
import { PublicJourney } from './PublicJourney';

const route = { kind: 'public_trigger', publicId: 'progress-test' } as const;

const accounts = {
  unknown: undefined,
  'signed out': { status: 'anonymous' },
  'may start': { status: 'authenticated', user: PUBLIC_USER },
  'may not start': { status: 'authenticated', user: { ...PUBLIC_USER, capabilities: [] } },
} satisfies Record<string, AuthState | undefined>;

const savedRequests = {
  none: () => undefined,
  new: () => createIntent(route),
  sent: () => {
    const intent = createIntent(route);
    const wireBody = JSON.stringify(intent.body);
    writeIntent({ ...intent, owner: PUBLIC_USER.id, submitted: true, wireBody });
  },
  'of another account': () => writeIntent({ ...createIntent(route), owner: 'another-owner' }),
  'refused for the sign-in': () =>
    writeIntent({
      ...createIntent(route),
      owner: PUBLIC_USER.id,
      credentialRecovery: 'refused',
    }),
  'renewed after the sign-in': () =>
    writeIntent({ ...createIntent(route), owner: PUBLIC_USER.id, credentialRecovery: 'retry' }),
};

const entries = {
  pending: () => new Promise<never>(() => undefined),
  declined: async () => ({ accepted: false }),
  accepted: async () => ({ accepted: true }),
};

/** Nothing that the page starts comes to an end, so each kind of progress stays visible. */
function open(
  saved: keyof typeof savedRequests,
  account: keyof typeof accounts,
  entry: keyof typeof entries,
) {
  savedRequests[saved]();
  const never = () => new Promise<never>(() => undefined);
  const state = accounts[account];
  const client = publicClient();
  vi.mocked(client.requests.preview).mockResolvedValue({ ...PUBLIC_PREVIEW, always_review: false });
  vi.mocked(client.requests.entryIntent).mockImplementation(entries[entry]);
  vi.mocked(client.requests.createOrResumeBound).mockImplementation(never);
  const provider = {
    current: vi.fn(async (): Promise<AuthState> => state ?? never()),
    signIn: vi.fn(never),
    signOut: vi.fn(async () => undefined),
  };
  render(
    <StrictMode>
      <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
        <PublicJourney client={client} route={route} onNavigate={vi.fn()} />
      </AuthContextProvider>
    </StrictMode>,
  );
  return {
    client,
    provider,
    user: userEvent.setup(),
    underWay: {
      'account check': () => state === undefined && provider.current.mock.calls.length > 0,
      'entry check': () =>
        entry === 'pending' && vi.mocked(client.requests.entryIntent).mock.calls.length > 0,
      'sign-in': () => provider.signIn.mock.calls.length > 0,
      request: () => vi.mocked(client.requests.createOrResumeBound).mock.calls.length > 0,
    },
  };
}

const network = vi.fn();
beforeEach(() => {
  network.mockReset().mockRejectedValue(new Error('offline'));
  vi.stubGlobal('fetch', network);
});
afterEach(() => {
  sessionStorage.clear();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const progress = () => screen.queryByRole('heading', { name: /^(Signing you|Preparing your)/ });

it.each([
  ['none', 'unknown', 'pending', 'account check'],
  ['none', 'unknown', 'accepted', 'account check'],
  ['none', 'signed out', 'pending', 'entry check'],
  ['none', 'signed out', 'accepted', 'sign-in'],
  ['none', 'may start', 'pending', 'entry check'],
  ['none', 'may start', 'accepted', 'request'],
  ['new', 'unknown', 'declined', 'account check'],
  ['new', 'may start', 'declined', 'request'],
  ['sent', 'may start', 'declined', 'request'],
] as const)(
  'shows progress for a saved request: %s, account: %s, entry: %s, because of the %s',
  async (saved, account, entry, cause) => {
    const { underWay } = open(saved, account, entry);
    await waitFor(() => expect(underWay[cause]()).toBe(true));
    await act(async () => undefined);
    expect(progress()).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Open in CMA' })).not.toBeInTheDocument();
  },
);

it.each([
  ['none', 'signed out', 'declined', 'Open in CMA'],
  ['none', 'may start', 'declined', 'Open in CMA'],
  ['none', 'may not start', 'pending', 'Open in CMA'],
  ['none', 'may not start', 'declined', 'Open in CMA'],
  ['none', 'may not start', 'accepted', 'Open in CMA'],
  ['new', 'signed out', 'declined', 'Open in CMA'],
  ['new', 'may not start', 'declined', 'Open in CMA'],
  ['sent', 'signed out', 'declined', 'Open in CMA'],
  ['of another account', 'signed out', 'declined', 'Open in CMA'],
  ['of another account', 'may start', 'declined', 'Open in CMA'],
  ['refused for the sign-in', 'unknown', 'declined', 'Sign in to CMA'],
  ['refused for the sign-in', 'may start', 'declined', 'Sign in to CMA'],
  ['renewed after the sign-in', 'may start', 'declined', 'Sign in to CMA'],
] as const)(
  'offers a button for a saved request: %s, account: %s, entry: %s',
  async (saved, account, entry, name) => {
    const { client } = open(saved, account, entry);
    await waitFor(() => expect(screen.getByRole('button', { name })).toBeEnabled());
    await act(async () => undefined);
    expect(screen.getByRole('button', { name })).toBeEnabled();
    expect(progress()).not.toBeInTheDocument();
    expect(client.requests.createOrResumeBound).not.toHaveBeenCalled();
  },
);

it.each([
  ['none', 'declined'],
  ['sent', 'declined'],
  ['of another account', 'declined'],
] as const)(
  'keeps the button waiting during the account check for a saved request: %s, entry: %s',
  async (saved, entry) => {
    const { underWay } = open(saved, 'unknown', entry);
    expect(await screen.findByRole('button', { name: 'Open in CMA' })).toBeDisabled();
    expect(underWay['account check']()).toBe(true);
    expect(progress()).not.toBeInTheDocument();
  },
);

it('keeps the button in place when a restored page checks the account again', async () => {
  const { provider } = open('none', 'signed out', 'declined');
  const start = await screen.findByRole('button', { name: 'Open in CMA' });
  await waitFor(() => expect(start).toBeEnabled());
  let answer!: (state: AuthState) => void;
  provider.current.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
  await act(async () => {
    window.dispatchEvent(Object.assign(new Event('pageshow'), { persisted: true }));
  });
  expect(start).toBeDisabled();
  expect(progress()).not.toBeInTheDocument();
  await act(async () => answer({ status: 'anonymous' }));
  expect(start).toBeEnabled();
});

it('offers the button after the account of a request was confirmed', async () => {
  vi.spyOn(window, 'open').mockReturnValue({
    opener: null,
    location: { href: '' },
    close: vi.fn(),
  } as unknown as Window);
  const { client, user } = open('new', 'may start', 'declined');
  vi.mocked(client.requests.createOrResumeBound).mockRejectedValueOnce(
    new ApiError(409, 'Another account.', 'command_subject_mismatch'),
  );
  await user.click(await screen.findByRole('button', { name: 'Sign in to CMA' }));
  network.mockResolvedValueOnce(
    Response.json({
      authenticated: true,
      subject: PUBLIC_USER.id,
      visitor: true,
      capabilities: PUBLIC_USER.capabilities,
    }),
  );
  await user.click(screen.getByRole('button', { name: 'Check signed-in account' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Open in CMA' })).toBeEnabled());
  expect(progress()).not.toBeInTheDocument();
  expect(client.requests.createOrResumeBound).toHaveBeenCalledOnce();
});
