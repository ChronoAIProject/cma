import { createContext, useContext } from 'react';
import type { AuthState, SignInOptions } from './types';

export interface AuthContextValue {
  readonly state: AuthState;
  readonly outage: Extract<AuthState, { status: 'error' }> | undefined;
  readonly retryAt: number | undefined;
  readonly sessionReadSignal: AbortSignal;
  readonly explicitlySignedOut: boolean;
  readonly retry: () => void;
  readonly signIn: (returnTo?: string, options?: SignInOptions) => Promise<void>;
  readonly signOut: (confirm?: boolean) => Promise<void>;
}

/** The provider lives in ./context. The data layer reads identity here without loading it. */
export const AuthContext = createContext<AuthContextValue | null>(null);

export function useIdentityUncertain(): boolean {
  const value = useContext(AuthContext);
  return value !== null && (value.outage !== undefined || value.state.status !== 'authenticated');
}

/** Account identity for optional owner controls; absent outside an authenticated shell. */
export function useAuthenticatedSubject(): string | undefined {
  const value = useContext(AuthContext);
  return value?.state.status === 'authenticated' ? value.state.user.id : undefined;
}

/** Access to background reads backed by the current same-origin session. */
export function useSessionReadSignal(): AbortSignal | undefined {
  return useContext(AuthContext)?.sessionReadSignal;
}
