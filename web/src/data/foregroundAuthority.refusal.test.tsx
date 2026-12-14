import { deferred } from './testing/deferred.test-support';
import { ApiError } from '@cma/client';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AuthContextProvider } from '../auth/context';
import type { AuthProvider, AuthState } from '../auth/types';
import { QueryIdentityProvider, ReadRuntimeProvider } from './QueryIdentityProvider';
import { bindAuthRuntime, createReadRuntime } from './readRuntime';
import { useAuthorizedQuery } from './useAuthorizedQuery';

const account: AuthState = {
  status: 'authenticated',
  user: { id: 'owner', handle: 'owner', capabilities: [], visitor: false },
};

it.each([401, 403, 404])(
  'keeps a %i refusal while a sibling resumes after account renewal',
  async (status) => {
    const refused = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(status, 'Denied'))
      .mockRejectedValue(new ApiError(503, 'Unavailable'));
    const eligible = vi.fn().mockResolvedValue({ value: 'eligible' });
    const current = vi.fn<AuthProvider['current']>().mockResolvedValue(account);
    const provider = { current, signIn: vi.fn(), signOut: vi.fn() };
    const runtime = createReadRuntime();
    bindAuthRuntime(provider, runtime);
    function Reader() {
      const identity = { userId: 'owner', authEpoch: 1 };
      const a = useAuthorizedQuery({ identity, key: ['refused'], read: refused });
      const b = useAuthorizedQuery({ identity, key: ['eligible'], read: eligible });
      return (
        <>
          <output aria-label="Refused read">{a.state.status}</output>
          <output aria-label="Eligible read">{b.state.status}</output>
          <button onClick={a.reload}>Retry refused read</button>
        </>
      );
    }
    render(
      <ReadRuntimeProvider runtime={runtime}>
        <AuthContextProvider provider={provider}>
          <QueryIdentityProvider epoch={1}>
            <Reader />
          </QueryIdentityProvider>
        </AuthContextProvider>
      </ReadRuntimeProvider>,
    );
    const a = screen.getByLabelText('Refused read');
    const b = screen.getByLabelText('Eligible read');
    await waitFor(() => expect(a).toHaveTextContent('error'));
    await waitFor(() => expect(b).toHaveTextContent('ready'));
    const confirmation = deferred<AuthState>();
    current.mockReturnValueOnce(confirmation.promise);
    await act(async () => fireEvent.focus(window));
    expect(eligible).toHaveBeenCalledOnce();
    await act(async () => confirmation.resolve(account));
    await waitFor(() => expect(eligible).toHaveBeenCalledTimes(2));
    expect(refused).toHaveBeenCalledOnce();
    expect(a).toHaveTextContent('error');
    await act(async () =>
      fireEvent.click(screen.getByRole('button', { name: 'Retry refused read' })),
    );
    expect(refused).toHaveBeenCalledTimes(2);
    expect(a).toHaveTextContent('error');
  },
);
