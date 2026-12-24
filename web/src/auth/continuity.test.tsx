import { useState } from 'react';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { agentDraftKey, saveAgentDraft } from '../agent/draftStorage';
import { AuthContextProvider, useAuth } from './context';
import { tabCleanup } from '../tabCleanup';
import { IdentityError, IdentityNotice } from './IdentityNotice';
import type { AuthProvider, AuthState } from './types';
import { readUsageReturn, saveUsageReturn } from '../state/usageReturn';
import { navigationFiltersKey } from '../state/navigationStorageKeys';

const signedIn: AuthState = {
  status: 'authenticated',
  user: {
    id: 'fixture-owner',
    handle: 'Fixture',
    capabilities: [],
    visitor: false,
  },
};
const outage: AuthState = {
  status: 'error',
  reason: 'identity_unavailable',
  message: 'The identity service is temporarily unavailable. Retrying shortly.',
};

function Draft() {
  const [draft, setDraft] = useState('');
  return (
    <textarea aria-label="Draft" value={draft} onChange={(event) => setDraft(event.target.value)} />
  );
}
function View() {
  const { state, signIn, signOut } = useAuth();
  return (
    <>
      <IdentityNotice />
      {state.status === 'authenticated' ? (
        <>
          <Draft />
          <button onClick={() => void signOut()}>Sign out</button>
        </>
      ) : state.status === 'error' ? (
        <IdentityError state={state} />
      ) : (
        <>
          <p>{state.status}</p>
          {state.status === 'anonymous' && <button onClick={() => void signIn()}>Sign in</button>}
        </>
      )}
    </>
  );
}
function setup(initial: AuthState = signedIn) {
  const current = vi.fn<() => Promise<AuthState>>().mockResolvedValue(initial);
  const signOut = vi.fn<() => Promise<void>>().mockResolvedValue(undefined);
  const provider: AuthProvider = { current, signIn: async () => {}, signOut };
  const view = render(
    <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
      <View />
    </AuthContextProvider>,
  );
  return { current, signOut, ...view };
}
beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it.each(['same owner', 'different owner'] as const)(
  'retains the hidden Agent draft through anonymous checks until the %s signs in',
  async (nextOwner) => {
    const { current, unmount } = setup();
    await act(async () => {});
    const key = agentDraftKey(signedIn.user.id, 'agt_draft');
    saveAgentDraft(signedIn.user.id, 'agt_draft', {
      revision: 'draft-revision',
      content: 'Unsent Agent draft',
      attachments: [],
    });
    const saved = sessionStorage.getItem(key);
    expect(saved).not.toBeNull();

    current.mockResolvedValue({ status: 'anonymous' });
    await act(async () => fireEvent(window, new Event('focus')));
    expect(screen.getByText('anonymous')).toBeInTheDocument();
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
    expect(sessionStorage.getItem(key)).toBe(saved);

    unmount();
    const reopened = setup({ status: 'anonymous' });
    await act(async () => {});
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Sign in' })));
    expect(screen.getByText('anonymous')).toBeInTheDocument();
    expect(sessionStorage.getItem(key)).toBe(saved);

    reopened.current.mockResolvedValue({
      ...signedIn,
      user: { ...signedIn.user, id: nextOwner === 'same owner' ? signedIn.user.id : 'next-owner' },
    });
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Sign in' })));
    expect(screen.getByRole('textbox')).toBeVisible();
    expect(sessionStorage.getItem(key)).toBe(nextOwner === 'same owner' ? saved : null);
  },
);

it('keeps the exact draft node through outage, automatic retries and recovery', async () => {
  const { current } = setup();
  await act(async () => {});
  const draft = screen.getByRole('textbox', { name: 'Draft' });
  fireEvent.change(draft, { target: { value: 'My unsent message' } });
  saveUsageReturn(signedIn.user.id, 'range=30d');
  const filters = navigationFiltersKey(signedIn.user.id, '');
  const preferences = '{"agent":"working","sandbox":"all"}';
  sessionStorage.setItem(filters, preferences);
  current.mockResolvedValue(outage);
  await act(async () => {
    fireEvent(window, new Event('focus'));
  });
  expect(screen.getByText(/Your drafts are still here/)).toBeInTheDocument();
  expect(screen.getByRole('textbox')).toBe(draft);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(3000);
  });
  expect(current).toHaveBeenCalledTimes(3);
  expect(draft).toHaveValue('My unsent message');
  expect(readUsageReturn(signedIn.user.id)).toBe('range=30d');
  expect(sessionStorage.getItem(filters)).toBe(preferences);
  current.mockResolvedValue(signedIn);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(6000);
  });
  expect(screen.getByRole('textbox')).toBe(draft);
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(60000);
  });
  expect(current).toHaveBeenCalledTimes(4);
});

it('keeps the editor mounted for same-account renewal and shows sign-in on revocation', async () => {
  const { current } = setup();
  await act(async () => {});
  const draft = screen.getByRole('textbox', { name: 'Draft' });
  fireEvent.change(draft, { target: { value: 'Unsent work' } });

  let finishRenewal!: (state: AuthState) => void;
  current.mockReturnValueOnce(new Promise((resolve) => (finishRenewal = resolve)));
  await act(async () => fireEvent(window, new Event('focus')));
  expect(current).toHaveBeenCalledTimes(2);
  expect(screen.getByRole('textbox', { name: 'Draft' })).toBe(draft);
  fireEvent.change(draft, { target: { value: 'Keep editing during renewal' } });
  await act(async () => {
    finishRenewal({ ...signedIn, user: { ...signedIn.user, handle: 'Renewed' } });
  });
  expect(screen.getByRole('textbox', { name: 'Draft' })).toBe(draft);
  expect(draft).toHaveValue('Keep editing during renewal');
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();

  current.mockResolvedValueOnce({ status: 'anonymous' });
  await act(async () => fireEvent(window, new Event('focus')));
  expect(screen.getByRole('button', { name: 'Sign in' })).toBeVisible();
  expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});

it('retries initial identity failure and stops retries after explicit rejection', async () => {
  const { current } = setup(outage);
  await act(async () => {});
  const alert = screen.getByRole('alert');
  expect(within(alert).getByRole('heading')).toHaveTextContent(
    'The identity service is temporarily unavailable',
  );
  expect(alert.textContent?.match(/identity service is temporarily unavailable/g)).toHaveLength(1);
  expect(
    within(alert).getByText('Retrying automatically. You can also try again now.'),
  ).toBeVisible();
  expect(within(alert).queryByText(outage.message)).not.toBeInTheDocument();
  current.mockResolvedValue({ status: 'anonymous' });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(3000);
  });
  expect(screen.getByText('anonymous')).toBeInTheDocument();
  expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(60000);
  });
  expect(current).toHaveBeenCalledTimes(2);
});

it('coalesces focus, online and manual retry while a check is pending', async () => {
  const { current } = setup(outage);
  await act(async () => {});
  let finish: (state: AuthState) => void = () => {};
  current.mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: 'Retry now' }));
    fireEvent(window, new Event('focus'));
    fireEvent(window, new Event('online'));
    fireEvent.click(screen.getByRole('button', { name: 'Retry now' }));
    await vi.advanceTimersByTimeAsync(3000);
  });
  expect(current).toHaveBeenCalledTimes(2);
  await act(async () => {
    finish(signedIn);
  });
  expect(screen.getByRole('textbox')).toBeInTheDocument();
});

it.each([
  { name: 'authenticated response', state: signedIn },
  {
    name: 'service error',
    state: { status: 'error', message: 'CMA could not verify your sign-in (HTTP 503).' },
  },
] satisfies { name: string; state: AuthState }[])(
  'ignores a late $name after sign-out and cancels timers on unmount',
  async ({ state }) => {
    const { current, unmount } = setup();
    await act(async () => {});
    let finish: (state: AuthState) => void = () => {};
    current.mockReturnValueOnce(new Promise((resolve) => (finish = resolve)));
    await act(async () => fireEvent(window, new Event('focus')));
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Sign out' })));
    await act(async () => {
      finish(state);
    });
    expect(screen.getByRole('button', { name: 'Sign in' })).toBeVisible();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    unmount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60000);
    });
    expect(current).toHaveBeenCalledTimes(2);
  },
);

it.each([
  new TypeError('Failed to fetch'),
  new DOMException('Operation timed out', 'TimeoutError'),
  new Error('Sign-out did not complete. Please try again.'),
])('keeps a failed sign-out available for an explicit retry (%s)', async (failure) => {
  const { current, signOut } = setup();
  signOut.mockRejectedValueOnce(failure).mockRejectedValueOnce(failure);
  await act(async () => {});
  const key = agentDraftKey(signedIn.user.id, 'agt_draft');
  saveAgentDraft(signedIn.user.id, 'agt_draft', {
    revision: 'unsent-revision',
    content: 'Unsent Agent draft',
    attachments: [],
  });
  const saved = sessionStorage.getItem(key);
  expect(saved).not.toBeNull();
  saveUsageReturn(signedIn.user.id, 'range=30d');
  const filters = navigationFiltersKey(signedIn.user.id, '');
  const preferences = '{"agent":"working","sandbox":"all"}';
  sessionStorage.setItem(filters, preferences);
  expect(readUsageReturn(signedIn.user.id)).toBe('range=30d');
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Sign out' })));

  expect(screen.getByRole('heading', { name: 'Sign-out did not complete' })).toBeVisible();
  expect(
    screen.getByText('Your sign-in may still be active. Try signing out again.'),
  ).toBeVisible();
  expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
  expect(sessionStorage.getItem(key)).toBe(saved);
  expect(readUsageReturn(signedIn.user.id)).toBe('range=30d');
  expect(sessionStorage.getItem(filters)).toBe(preferences);
  await act(async () => {
    fireEvent(window, new Event('online'));
    fireEvent(window, new Event('focus'));
    fireEvent(window, new PageTransitionEvent('pagehide', { persisted: true }));
    fireEvent(window, new PageTransitionEvent('pageshow', { persisted: true }));
    await vi.advanceTimersByTimeAsync(30000);
  });
  expect(current).toHaveBeenCalledTimes(1);
  expect(signOut).toHaveBeenCalledTimes(1);

  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Retry sign-out' })));
  expect(signOut).toHaveBeenCalledTimes(2);
  expect(sessionStorage.getItem(key)).toBe(saved);
  expect(screen.getByRole('heading', { name: 'Sign-out did not complete' })).toBeVisible();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Retry sign-out' })));
  expect(signOut).toHaveBeenCalledTimes(3);
  expect(current).toHaveBeenCalledTimes(1);
  expect(screen.getByText('anonymous')).toBeVisible();
  expect(sessionStorage.getItem(key)).toBeNull();
  expect(sessionStorage.getItem(filters)).toBeNull();
  expect(readUsageReturn(signedIn.user.id)).toBe('');
});
