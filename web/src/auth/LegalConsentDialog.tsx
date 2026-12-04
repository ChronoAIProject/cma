import { useBootstrapRead } from '../data/bootstrapRead';
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { Button } from '../ui/Button';
import { focusTarget } from '../ui/focus';
import { Modal } from '../ui/Modal';
import { matchesRecoveredConsent, rememberRecoveredConsent } from './legalConsentRecovery';
import { legalTermsFrom } from './nyxid';
import type { LegalTerms } from './types';
import './LegalConsentDialog.css';

type LegalConsentClient = NonNullable<CmaWebClient['legalConsent']>;

/** Refusals after which no consent can or need be recorded for this session. */
const NOT_REQUIRED = new Set([
  'legal_terms_not_configured',
  'legal_consent_requires_owner_session',
  'account_deletion_in_progress',
]);

type Phase =
  | { readonly kind: 'checking' }
  | {
      readonly kind: 'required';
      readonly accepting: boolean;
      readonly error?: string;
      readonly refreshed?: boolean;
    }
  | { readonly kind: 'outdated'; readonly stage: 'prompt' | 'loading' | 'failed' }
  | { readonly kind: 'unavailable' }
  | { readonly kind: 'done' };

function notRequired(error: unknown): boolean {
  return (
    error instanceof ApiError &&
    (error.status === 401 || (error.code !== undefined && NOT_REQUIRED.has(error.code)))
  );
}

/**
 * Ask a signed-in owner to accept the published terms before continuing.
 *
 * The dialog cannot be dismissed while acceptance is outstanding: the owner
 * either accepts this exact version or signs out. Defer the enclosed dialog
 * until consent is confirmed or the session does not require it, so only one
 * dialog can own focus.
 */
export function LegalConsentDialog({
  terms: initialTerms,
  owner,
  client,
  onTermsResolved,
  onSignOut,
  checkingFallback,
  children,
}: {
  readonly terms: LegalTerms;
  readonly owner?: string;
  readonly client: LegalConsentClient;
  readonly onTermsResolved?: (terms: LegalTerms | undefined) => void;
  readonly onSignOut: () => void;
  readonly checkingFallback?: ReactNode;
  readonly children?: ReactNode;
}) {
  const read = useBootstrapRead();
  const [phase, setPhase] = useState<Phase>({ kind: 'checking' });
  const [terms, setTerms] = useState(initialTerms);
  const [check, setCheck] = useState<{ rejectedVersion?: string }>({});
  const recoveryMessage = useRef<HTMLParagraphElement>(null);
  const termsLink = useRef<HTMLAnchorElement>(null);

  useLayoutEffect(() => {
    if (phase.kind === 'outdated' || (phase.kind === 'required' && phase.error))
      focusTarget(recoveryMessage.current);
    else if (phase.kind === 'required' && (phase.accepting || phase.refreshed))
      focusTarget(termsLink.current);
  }, [phase]);
  useEffect(() => {
    const request = read((signal) => client.status({ signal }));
    void request.result.then(
      (status) => {
        if (request.cancelled) return;
        const current = legalTermsFrom(status);
        if (check.rejectedVersion !== undefined) {
          // Replicas can briefly disagree during a rollout. Keep the rejected version blocked.
          if (current === undefined || current.version === check.rejectedVersion) {
            setPhase({ kind: 'outdated', stage: 'failed' });
            return;
          }
          setTerms(current);
          onTermsResolved?.(current);
          setPhase({ kind: 'required', accepting: false, refreshed: true });
          return;
        }
        const sameVersion = status.version === initialTerms.version;
        const recovered =
          !sameVersion &&
          current !== undefined &&
          matchesRecoveredConsent(owner, initialTerms.version, current.version);
        const resolved = sameVersion || recovered ? current : undefined;
        if (resolved !== undefined) setTerms(resolved);
        onTermsResolved?.(resolved);
        const accepted = status.accepted_at !== null && (sameVersion || recovered);
        setPhase(accepted ? { kind: 'done' } : { kind: 'required', accepting: false });
      },
      (error: unknown) => {
        if (request.cancelled) return;
        const exempt = check.rejectedVersion === undefined && notRequired(error);
        if (exempt) onTermsResolved?.(undefined);
        setPhase(
          check.rejectedVersion !== undefined
            ? { kind: 'outdated', stage: 'failed' }
            : exempt
              ? { kind: 'done' }
              : { kind: 'unavailable' },
        );
      },
    );
    return request.cancel;
  }, [client, initialTerms.version, owner, check, onTermsResolved, read]);

  if (phase.kind === 'checking') return checkingFallback ?? null;
  if (phase.kind === 'done') return children ?? null;
  const accept = () => {
    if (phase.kind !== 'required' || phase.accepting) return;
    setPhase({ kind: 'required', accepting: true });
    client.accept({ version: terms.version }).then(
      (receipt) => {
        if (
          owner !== undefined &&
          check.rejectedVersion === initialTerms.version &&
          receipt.version === terms.version &&
          receipt.accepted_at !== null
        ) {
          rememberRecoveredConsent(owner, initialTerms.version, receipt.version);
        }
        setPhase({ kind: 'done' });
      },
      (error: unknown) => {
        if (notRequired(error)) return setPhase({ kind: 'done' });
        if (error instanceof ApiError && error.code === 'legal_terms_version_mismatch') {
          setPhase({ kind: 'outdated', stage: 'prompt' });
          return;
        }
        setPhase({
          kind: 'required',
          accepting: false,
          error:
            error instanceof ApiError && error.code === 'legal_consent_sign_in_required'
              ? 'Your sign-in could not be confirmed. Sign out and sign in again to accept the terms.'
              : 'Your acceptance could not be recorded. Try again.',
        });
      },
    );
  };
  const busy = phase.kind === 'required' && phase.accepting;
  const outdated = phase.kind === 'outdated';
  const loading = outdated && phase.stage === 'loading';
  return (
    <Modal
      open
      dismissible={false}
      onClose={() => {}}
      title="Review the terms"
      description={
        outdated
          ? undefined
          : `Before you continue, review and accept version ${terms.version} of the Terms of Service and Privacy Notice.`
      }
      footer={
        <>
          <Button variant="outline" onClick={onSignOut} disabled={busy}>
            Sign out
          </Button>
          {phase.kind === 'unavailable' ? (
            <Button variant="primary" onClick={() => setCheck({})}>
              Try again
            </Button>
          ) : outdated ? (
            <Button
              variant="primary"
              disabled={loading}
              onClick={() => {
                setPhase({ kind: 'outdated', stage: 'loading' });
                setCheck({ rejectedVersion: terms.version });
              }}
            >
              {loading ? 'Loading current terms…' : 'Load current terms'}
            </Button>
          ) : (
            <Button variant="primary" onClick={accept} disabled={busy}>
              {busy ? 'Accepting…' : 'Accept and continue'}
            </Button>
          )}
        </>
      }
    >
      {outdated ? (
        <p
          className="legal-consent__message"
          ref={recoveryMessage}
          tabIndex={-1}
          role={loading ? 'status' : 'alert'}
        >
          {phase.stage === 'failed'
            ? 'We could not load the current terms. Try again.'
            : loading
              ? 'Loading the updated documents.'
              : 'These terms have been updated. Load the current version to review and continue.'}
        </p>
      ) : (
        <>
          <ul className="legal-consent__documents">
            <li>
              <a ref={termsLink} href={terms.termsUrl} target="_blank" rel="noopener noreferrer">
                Terms of Service
              </a>
            </li>
            <li>
              <a href={terms.privacyUrl} target="_blank" rel="noopener noreferrer">
                Privacy Notice
              </a>
            </li>
          </ul>
          {phase.kind === 'unavailable' ? (
            <p role="alert">We could not check whether you have accepted these terms.</p>
          ) : phase.error === undefined ? null : (
            <p className="legal-consent__message" ref={recoveryMessage} tabIndex={-1} role="alert">
              {phase.error}
            </p>
          )}
        </>
      )}
    </Modal>
  );
}
