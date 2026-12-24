import { act, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { DocumentReadOptions } from '../api/documents';
import { AuthContextProvider, useAuth } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthProvider, AuthState } from '../auth/types';
import { DocumentPage } from './DocumentPage';
import { client, id, view } from './DocumentPage.testFixture';

const fixtureShare = 'b'.repeat(64);
const link = `/artifacts/${id}`;
const signedIn = (name: string): AuthState => ({
  status: 'authenticated',
  user: { id: name, handle: name, capabilities: [], visitor: false },
});

function setup(initial: AuthState) {
  let current = initial;
  const provider: AuthProvider = {
    current: vi.fn(async () => current),
    signIn: vi.fn(async () => {}),
    signOut: vi.fn(async () => {
      current = { status: 'anonymous' };
    }),
  };
  const reads: { viewer: string; shared: boolean }[] = [];
  const read = async (_id: string, options?: DocumentReadOptions) => {
    if (current.status !== 'authenticated') throw new Error('Expected an authenticated read');
    reads.push({ viewer: current.user.id, shared: options?.shareToken === fixtureShare });
    return view;
  };
  const api = client({ read });
  let auth: ReturnType<typeof useAuth>;
  function Body() {
    auth = useAuth();
    if (auth.state.status !== 'authenticated') return <p>{auth.state.status}</p>;
    return <DocumentPage client={api} id={id} viewer={auth.state.user.id} onNavigate={vi.fn()} />;
  }
  render(
    <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
      <Body />
    </AuthContextProvider>,
  );
  return {
    reads,
    provider,
    signIn: () => auth.signIn(),
    signOut: () => auth.signOut(),
    refresh: () => auth.retry(),
    identity: (state: AuthState) => {
      current = state;
    },
  };
}

beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  window.history.replaceState({}, '', `${link}#token=${fixtureShare}`);
});
afterEach(() => vi.restoreAllMocks());

it.each(['switch', 'sign-out', 'sign-out with storage removal refused'])(
  'does not reuse share access after %s',
  async (transition) => {
    const app = setup(signedIn('first'));
    await waitFor(() => expect(app.reads).toContainEqual({ viewer: 'first', shared: true }));
    expect(window.location.hash).toBe('');
    if (transition === 'sign-out with storage removal refused') {
      const remove = Storage.prototype.removeItem;
      vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(function (this: Storage, key) {
        if (key.startsWith('cma:document-share:')) throw new Error('Removal refused');
        remove.call(this, key);
      });
    }
    if (transition !== 'switch') await act(() => app.signOut());
    app.identity(signedIn('second'));
    await act(async () => {
      if (transition === 'switch') app.refresh();
      else await app.signIn();
    });
    await waitFor(() => expect(app.reads.some(({ viewer }) => viewer === 'second')).toBe(true));
    expect(
      app.reads.filter(({ viewer }) => viewer === 'second').every(({ shared }) => !shared),
    ).toBe(true);
  },
);

it('retains a fresh share for the first verified sign-in', async () => {
  const app = setup({ status: 'anonymous' });
  await screen.findByText('anonymous');
  vi.mocked(app.provider.signIn).mockImplementation(async (returnTo) => {
    expect(returnTo).toBe(link);
    expect(window.location.hash).toBe('');
    app.identity(signedIn('first'));
  });
  await act(() => app.signIn());
  await waitFor(() => expect(app.reads).toContainEqual({ viewer: 'first', shared: true }));
});

it('ignores a sign-in callback superseded by confirmed sign-out', async () => {
  const app = setup({ status: 'anonymous' });
  await screen.findByText('anonymous');
  let completeSignIn!: () => void;
  vi.mocked(app.provider.signIn).mockImplementation(
    () => new Promise<void>((resolve) => (completeSignIn = resolve)),
  );
  let pendingSignIn!: Promise<void>;
  await act(async () => {
    pendingSignIn = app.signIn();
  });
  await act(() => app.signOut());
  app.identity(signedIn('other'));
  await act(async () => {
    completeSignIn();
    await pendingSignIn;
  });
  expect(app.reads).toEqual([]);
  expect(sessionStorage.getItem(`cma:document-share:${id}`)).toBeNull();
});
