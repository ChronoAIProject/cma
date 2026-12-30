import type { KeyboardEvent } from 'react';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { useRetryCooldown } from '../vocabulary/useRetryCooldown';
import { retrySentence } from '../vocabulary/limits';
import { useAuth } from './context';
import type { AuthState } from './types';

function ignoreHeldRetryKey(event: KeyboardEvent<HTMLButtonElement>) {
  if (event.repeat && (event.key === 'Enter' || event.key === ' ')) event.preventDefault();
}

export function IdentityNotice() {
  const { state, outage, retry, retryAt } = useAuth();
  const waiting = useRetryCooldown(retryAt);
  if (outage === undefined || state.status !== 'authenticated') return null;
  return (
    <Alert
      tone="warning"
      title="Your sign-in could not be checked"
      actions={
        <Button
          variant="outline"
          size="sm"
          onClick={retry}
          onKeyDown={ignoreHeldRetryKey}
          disabled={waiting}
        >
          Retry now
        </Button>
      }
    >
      <p>Your drafts are still here. You can keep editing.</p>
      {waiting && <p>{retrySentence(retryAt)}</p>}
    </Alert>
  );
}

export function IdentityError({
  state,
}: {
  readonly state: Extract<AuthState, { status: 'error' }>;
}) {
  const { retry, retryAt, signOut } = useAuth();
  const waiting = useRetryCooldown(retryAt);
  const identityUnavailable = state.reason === 'identity_unavailable';
  if (state.reason === 'sign_out_failed') {
    return (
      <main className="app-error" role="alert">
        <h1 className="app-error__title">Sign-out did not complete</h1>
        <p className="app-error__next">Your sign-in may still be active. Try signing out again.</p>
        <Button variant="primary" onClick={() => void signOut(state.canContinueSignOut)}>
          {state.canContinueSignOut ? 'Continue sign-out' : 'Retry sign-out'}
        </Button>
      </main>
    );
  }
  return (
    <main className="app-error" role="alert">
      <h1 className="app-error__title">
        {identityUnavailable
          ? 'The identity service is temporarily unavailable'
          : 'CMA could not verify your sign-in'}
      </h1>
      <p className="app-error__next">
        {waiting
          ? retrySentence(retryAt)
          : state.reason === undefined
            ? 'Try checking your sign-in again.'
            : 'Retrying automatically. You can also try again now.'}
      </p>
      <Button variant="primary" onClick={retry} onKeyDown={ignoreHeldRetryKey} disabled={waiting}>
        Retry now
      </Button>
    </main>
  );
}
