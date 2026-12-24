import { Presence, usePresenceExiting } from '../ui/Presence';
import { useEffect, useRef, useState } from 'react';
import { createRequestCancellation, createClient } from '@cma/client';
import { Button } from '../ui/Button';
import { useAuth } from './context';
import { useLocalActionMutation } from '../data/localActionMutation';
import { beginSignIn, changeSignIn } from '../state/signIn';
import './SandboxCredentialSetup.css';

export function SandboxCredentialSetup({
  returnTo = '/',
  expectedSubject,
  onChecked,
}: {
  readonly returnTo?: string;
  readonly expectedSubject?: string;
  readonly onChecked: (subject: string) => void;
}) {
  const exiting = usePresenceExiting();
  const { state } = useAuth();
  const [owner] = useState(
    expectedSubject ?? (state.status === 'authenticated' ? state.user.id : undefined),
  );
  const [auth] = useState(() => createClient().auth);
  const [opened, setOpened] = useState(false);
  const [blocked, setBlocked] = useState(false);
  const checkMutation = useLocalActionMutation();
  const busy = checkMutation.isPending;
  const [error, setError] = useState<string>();
  const popup = useRef<Window | null>(null);
  const request = useRef<AbortController | undefined>(undefined);
  const login = auth.loginUrl({ returnTo });
  useEffect(() => {
    if (exiting) return;
    return () => {
      request.current?.abort();
      popup.current?.close();
    };
  }, [exiting]);
  const open = () => {
    if (request.current !== undefined) return;
    popup.current?.close();
    popup.current = window.open('about:blank', '_blank', 'popup,width=520,height=720');
    setError(undefined);
    setBlocked(popup.current === null);
    if (popup.current !== null) {
      popup.current.opener = null;
      beginSignIn(popup.current);
      popup.current.location.href = login;
      setOpened(true);
    }
  };
  const check = () => {
    if (request.current !== undefined || !opened) return;
    const controller = createRequestCancellation();
    request.current = controller;
    setError(undefined);
    checkMutation.run(async () => {
      try {
        controller.signal.throwIfAborted();
        const session = await auth.readSession({ signal: controller.signal });
        if (controller.signal.aborted) return;
        if (!session.authenticated || owner === undefined || session.subject !== owner) {
          setError('Sign in with the same CMA account that made this request.');
          return;
        }
        // A window that was closed at once, or opened by the link, has not reported this sign-in.
        changeSignIn();
        // Identity matches; only the subsequent command can prove credential readiness.
        onChecked(owner);
      } catch {
        if (!controller.signal.aborted)
          setError('Your CMA account could not be checked. Try again.');
      } finally {
        request.current = undefined;
      }
    });
  };
  return (
    <section className="sandbox-credential-setup" aria-label="CMA sign-in required">
      <Button variant="primary" size="sm" onClick={open} disabled={busy}>
        Sign in to CMA
      </Button>
      {blocked ? (
        <>
          <p>The sign-in window was blocked.</p>
          <a
            href={login}
            target="_blank"
            rel="noopener noreferrer"
            onClick={() => {
              changeSignIn();
              setOpened(true);
            }}
          >
            Open CMA sign-in
          </a>
        </>
      ) : null}
      {opened ? (
        <Button variant="outline" size="sm" onClick={check} disabled={busy}>
          {busy ? 'Checking account' : 'Check signed-in account'}
        </Button>
      ) : null}
      <Presence>{error === undefined ? null : <p role="alert">{error}</p>}</Presence>
    </section>
  );
}
