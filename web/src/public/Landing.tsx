import { useEffect, useState } from 'react';
import { ApiError, type TriggerPreview } from '@cma/client';
import { readSignupOptions, type SignupOptions } from '../auth/signup';
import { Button } from '../ui/Button';
import { useRetryCooldown } from '../ui/useRetryCooldown';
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
  const [signup, setSignup] = useState<SignupOptions | 'unavailable'>();
  const [throttle, setThrottle] = useState<{ message: string; retryAt?: number }>();
  const [attempt, retry] = useState(0);
  const signupCoolingDown = useRetryCooldown(throttle?.retryAt);
  useEffect(() => {
    if (!anonymous) return;
    const controller = new AbortController();
    void readSignupOptions(controller.signal).then(
      (value) => {
        if (!controller.signal.aborted) {
          setThrottle(undefined);
          setSignup(value);
        }
      },
      (error: unknown) => {
        if (controller.signal.aborted) return;
        const retryAt = error instanceof ApiError ? retryDeadline(error.retryAfterMs) : undefined;
        const message = error instanceof ApiError ? limitMessage(error, retryAt) : undefined;
        setThrottle(message === undefined ? undefined : { message, retryAt });
        setSignup('unavailable');
      },
    );
    return () => controller.abort();
  }, [anonymous, attempt]);
  return (
    <>
      <header className="public-heading">
        <p>{publicCopy.from(preview.publisher_display_name)}</p>
        <h1>{preview.title}</h1>
        <p>{preview.description}</p>
      </header>
      {preview.availability !== 'published' ? (
        <p role="status">{publicCopy.unavailable}</p>
      ) : (
        <>
          <WhatHappensNext sentences={preview.what_happens} />
          <div className="public-actions">
            <Button
              variant="primary"
              disabled={busy || (anonymous && signupCoolingDown)}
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
                    disabled={busy || signupCoolingDown}
                    onClick={() => {
                      setSignup(undefined);
                      retry((previous) => previous + 1);
                    }}
                  >
                    Check account options
                  </Button>
                </>
              ) : (
                <p>
                  {signup === 'unavailable' ? publicCopy.signupUnavailable : signupSentence(signup)}
                </p>
              )}
              {signup !== 'unavailable' && signup.registerAvailable ? (
                <>
                  <Button onClick={onRegister} disabled={busy}>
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
