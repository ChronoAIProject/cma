import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from './App';
import { AuthContextProvider } from './auth/context';
import { tabCleanup } from './tabCleanup';
import { createNyxidAuthProvider } from './auth/nyxid';
import { SIGN_OUT_NOTICE_KEY } from './state/authRecovery';

beforeEach(() => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      if (url === '/auth/session') return Response.json({ authenticated: false }, { status: 401 });
      throw new Error(`Unexpected request: ${url}`);
    }),
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.removeItem(SIGN_OUT_NOTICE_KEY);
  window.history.replaceState(null, '', '/');
});

describe.each([false, true])('Landing sign-in with explicit sign-out %s', (signedOut) => {
  it.each([
    ['/', '/agent-manager', 'click', 1440],
    ['/agent-manager', '/agent-manager', 'Enter', 390],
    ['/bots', '/bots', 'click', 1440],
    ['/bots', '/bots', 'Enter', 390],
    ['/event-gateway', '/event-gateway', 'Enter', 390],
  ] as const)(
    '%s requests return_to=%s using %s at %ipx',
    async (path, returnTo, activation, width) => {
      window.history.replaceState(null, '', path);
      const assign = vi.fn();
      vi.stubGlobal('location', Object.assign(new URL(window.location.href), { assign }));
      vi.stubGlobal('innerWidth', width);
      render(
        <AuthContextProvider tabCleanup={tabCleanup} provider={createNyxidAuthProvider()}>
          <App />
        </AuthContextProvider>,
      );
      await screen.findByRole('button', { name: 'Get Started' });
      if (signedOut) {
        const notice = crypto.randomUUID();
        localStorage.setItem(SIGN_OUT_NOTICE_KEY, notice);
        act(() => {
          window.dispatchEvent(
            new StorageEvent('storage', { key: SIGN_OUT_NOTICE_KEY, newValue: notice }),
          );
        });
      }
      expect(assign).not.toHaveBeenCalled();
      const user = userEvent.setup();
      const button = screen.getByRole('button', { name: 'Get Started' });
      if (activation === 'Enter') {
        act(() => button.focus());
        await user.keyboard('{Enter}');
      } else await user.click(button);

      await waitFor(() => expect(assign).toHaveBeenCalledOnce());
      const login = new URL(String(assign.mock.calls[0]?.[0]), window.location.origin);
      expect(login.pathname).toBe('/auth/login');
      expect(login.searchParams.get('prompt')).toBeNull();
      expect(login.searchParams.get('return_to')).toBe(returnTo);
    },
  );
});
