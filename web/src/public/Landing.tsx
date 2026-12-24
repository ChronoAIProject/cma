import { useBootstrapRead } from '../data/bootstrapRead';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ApiError, type TriggerPreview } from '@cma/client';
import { readSignupOptions, type SignupOptions } from '../auth/signup';
import { Button } from '../ui/Button';
import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import { useRetryCooldown } from '../vocabulary/useRetryCooldown';
import { limitMessage, retryDeadline } from '../vocabulary/limits';
import { LegalNotice } from '../auth/LegalNotice';
import type { LegalTerms } from '../auth/types';
import { buttonNames, publicCopy, signupSentence } from '../vocabulary/needs';
import { Details } from './Details';
import { WhatHappensNext } from './WhatHappensNext';

export function Landing({
  preview,
  anonymous,
  legalTerms,
  busy,
  onStart,
  onRegister,
}: {
  readonly preview: TriggerPreview;
  readonly anonymous: boolean;
  /** Published terms the visitor accepts by creating an account. */
  readonly legalTerms?: LegalTerms;
  readonly busy: boolean;
  readonly onStart: () => void;
  readonly onRegister: () => void;
}) {
  const read = useBootstrapRead();
  const [signup, setSignup] = useState<SignupOptions | 'unavailable'>();
  const [throttle, setThrottle] = useState<{ message: string; retryAt?: number }>();
  const [attempt, retry] = useState(0);
  const [checking, setChecking] = useState(false);
  const recheckButton = useRef<HTMLButtonElement>(null);
  const registerButton = useRef<HTMLButtonElement>(null);
  const signupMessage = useRef<HTMLParagraphElement>(null);
  const restoreFocus = useRef(false);
  const signupCoolingDown = useRetryCooldown(throttle?.retryAt);
  const recheckDisabled = busy || signupCoolingDown || checking;
  useLayoutEffect(() => {
    if (checking || !restoreFocus.current) return;
    restoreFocus.current = false;
    const register = registerButton.current;
    focusWhenUnclaimed(register && !register.disabled ? register : signupMessage.current);
  }, [checking]);
  useEffect(() => {
    if (!anonymous) return;
    const request = read(readSignupOptions);
    const finish = (keepRecheck: boolean) => {
      restoreFocus.current = !keepRecheck && recheckButton.current === document.activeElement;
      setChecking(false);
    };
    void request.result.then(
      (value) => {
        if (!request.cancelled) {
          finish(false);
          setThrottle(undefined);
          setSignup(value);
        }
      },
      (error: unknown) => {
        if (request.cancelled) return;
        const retryAt = error instanceof ApiError ? retryDeadline(error.retryAfterMs) : undefined;
        const message = error instanceof ApiError ? limitMessage(error, retryAt) : undefined;
        finish(message !== undefined);
        setThrottle(message === undefined ? undefined : { message, retryAt });
        setSignup('unavailable');
      },
    );
    return request.cancel;
  }, [anonymous, attempt, read]);
  return (
    <>
      <header className="public-heading">
        <p>{publicCopy.from(preview.publisher_display_name)}</p>
        <h1>{preview.title}</h1>
        <p>{preview.description}</p>
      </header>
      {preview.availability !== 'published' ? (
        <AsyncStatus as="p" live="polite">
          {publicCopy.unavailable}
        </AsyncStatus>
      ) : (
        <>
          <WhatHappensNext sentences={preview.what_happens} />
          <div className="public-actions">
            <Button
              variant="primary"
              disabled={busy || (anonymous && (signupCoolingDown || checking))}
              onClick={onStart}
            >
              {buttonNames[preview.button_label]}
            </Button>
          </div>
          {anonymous && signup !== undefined ? (
            <div className="public-signup">
              {throttle ? (
                <>
                  <p role="alert">Account options could not be checked. {throttle.message}</p>
                  <Button
                    variant="outline"
                    size="sm"
                    ref={recheckButton}
                    aria-disabled={recheckDisabled || undefined}
                    onClick={() => {
                      if (recheckDisabled) return;
                      setChecking(true);
                      retry((previous) => previous + 1);
                    }}
                  >
                    Check account options
                  </Button>
                  <AsyncStatus as="p" live="polite">
                    {checking ? 'Checking account options…' : null}
                  </AsyncStatus>
                </>
              ) : (
                <p ref={signupMessage} tabIndex={-1}>
                  {signup === 'unavailable' ? publicCopy.signupUnavailable : signupSentence(signup)}
                </p>
              )}
              {signup !== 'unavailable' && signup.registerAvailable ? (
                <>
                  <Button
                    variant="outline"
                    size="sm"
                    ref={registerButton}
                    onClick={onRegister}
                    disabled={busy}
                  >
                    {publicCopy.createAccount}
                  </Button>
                  {preview.signup_hint === undefined ? null : <p>{preview.signup_hint}</p>}
                  {legalTerms === undefined ? null : <LegalNotice terms={legalTerms} />}
                </>
              ) : null}
            </div>
          ) : null}
          <Details preview={preview} />
        </>
      )}
    </>
  );
}
