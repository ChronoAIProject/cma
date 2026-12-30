import { clearSignedOutTab } from '../auth/tabRecovery';
import { tabCleanup } from '../tabCleanup';
import { act, fireEvent, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { AuthContextProvider, useAuth } from '../auth/context';
import type { AuthState } from '../auth/types';
import { creationClient } from '../test/creation';
import { profileClient } from '../test/profiles';
import { renderWithQueryClient } from '../test/query';
import { handoffGeneration } from '../state/verifiedHandoff';
import { BotNew } from './BotNew';
import { retainFatherDraftForSignIn } from './fatherDraft';
import { botClient } from './fixtures.test-support';

const draft = { v: 1, name: 'Fixture assistant', instructions: 'Review fixture documents.' };
const account = (id: string): AuthState => ({
  status: 'authenticated',
  user: { id, handle: id, visitor: false, capabilities: [] },
});

beforeEach(() => clearSignedOutTab(tabCleanup));
afterEach(() => {
  vi.restoreAllMocks();
  window.history.replaceState(null, '', '/');
});

it.each(['switch', 'sign out', 'sign out with storage refusal'] as const)(
  'isolates a recovered setup across %s',
  async (transition) => {
    window.history.replaceState(
      null,
      '',
      '/bots/new?setup=' + encodeURIComponent(JSON.stringify(draft)),
    );
    retainFatherDraftForSignIn(handoffGeneration());
    window.history.replaceState(null, '', '/bots/new');

    let identity = account('first');
    const provider = {
      current: async () => identity,
      signIn: async () => {
        identity = account('second');
      },
      signOut: async () => {
        identity = { status: 'anonymous' };
      },
    };
    const authoring = profileClient({ createProfile: vi.fn(), publishProfile: vi.fn() });
    const bots = botClient();
    const profiles = creationClient();
    function Setup() {
      const auth = useAuth();
      const user = auth.state.status === 'authenticated' ? auth.state.user : undefined;
      return (
        <>
          <output aria-label="Identity">{user?.id ?? auth.state.status}</output>
          <button onClick={auth.retry}>Refresh identity</button>
          <button onClick={() => void auth.signOut()}>Sign out</button>
          <button onClick={() => void auth.signIn()}>Sign in</button>
          {user && (
            <BotNew
              key={user.id}
              client={bots}
              profiles={profiles}
              agentProfiles={authoring}
              viewer={user.id}
              viewerLabel={user.handle}
              retain={vi.fn()}
              onNavigate={vi.fn()}
            />
          )}
        </>
      );
    }
    renderWithQueryClient(
      <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
        <Setup />
      </AuthContextProvider>,
    );
    expect(await screen.findByLabelText('Agent instructions')).toHaveValue(draft.instructions);
    if (transition === 'switch') {
      identity = account('second');
      await act(async () =>
        fireEvent.click(screen.getByRole('button', { name: 'Refresh identity' })),
      );
    } else {
      if (transition === 'sign out with storage refusal') {
        const storage = Object.getPrototypeOf(sessionStorage);
        const remove = storage.removeItem;
        vi.spyOn(storage, 'removeItem').mockImplementation(function (this: Storage, key: unknown) {
          if (typeof key === 'string' && key.startsWith('cma:bot-father-draft:'))
            throw new DOMException('Storage removal refused', 'SecurityError');
          remove.call(this, key);
        });
      }
      await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Sign out' })));
      expect(screen.getByLabelText('Identity')).toHaveTextContent('anonymous');
      await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Sign in' })));
    }
    expect(screen.getByLabelText('Identity')).toHaveTextContent('second');
    expect(screen.queryByLabelText('Agent instructions')).toBeNull();
    expect(authoring.createProfile).not.toHaveBeenCalled();
    expect(authoring.publishProfile).not.toHaveBeenCalled();
  },
);
