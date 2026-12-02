import { useEffect, useRef, useState } from 'react';
import { ApiError, type AccountDeletionReceipt } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { useCmaClient } from '../api/context';
import { useAuth } from '../auth/context';
import { useConsentDocuments } from '../auth/ConsentDocuments';
import { legalTermsOf } from '../auth/types';
import { ProvisioningProgress } from '../sandbox/ProvisioningProgress';
import type { ProvisioningStep } from '../sandbox/progress';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { PageHeader } from '../ui/PageHeader';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import '../services/Services.css';
import './AccountDeletionPage.css';

type StatusReader = NonNullable<CmaWebClient['accountDeletion']>;
type Reading =
  | { readonly kind: 'receipt'; readonly receipt: AccountDeletionReceipt }
  | { readonly kind: 'absent' | 'owner_required' | 'unavailable' };

export function AccountDeletionPage({ onBack }: { readonly onBack: () => void }) {
  const { state, outage, retry, signIn, sessionReadSignal } = useAuth();
  const client = useCmaClient().accountDeletion;
  const heading = useRef<HTMLHeadingElement>(null);
  const privacyUrl = useConsentDocuments(legalTermsOf(state))?.privacyUrl;
  const signInToCma = () => void signIn('/agent-manager');
  const signedIn = state.status === 'authenticated' && !state.user.visitor;
  useDocumentTitle('Account deletion', 'task');
  useEffect(() => heading.current?.focus(), []);

  return (
    <main className="service-page">
      <PageHeader
        title="Account deletion"
        headingRef={heading}
        actions={<Button onClick={onBack}>Back to CMA</Button>}
      />
      <section className="service-panel" aria-labelledby="deletion-scope">
        <h2 id="deletion-scope">What account deletion covers</h2>
        <p>
          Deleting your CMA account is permanent. Access to CMA resources is revoked when a request
          is accepted.
        </p>
        <ul className="account-deletion-scope">
          <li>Your Sandboxes and their stored Workspace files</li>
          <li>Your retained Agent conversations, saved documents and other CMA account records</li>
          <li>CMA-managed credentials associated with your account</li>
        </ul>
        <p>
          Backups, logs and records subject to legal retention can have separate retention periods.
          Connected third-party accounts are managed by their own providers.
        </p>
        {privacyUrl && (
          <a href={privacyUrl} target="_blank" rel="noopener noreferrer">
            Privacy Notice
          </a>
        )}
      </section>
      <section className="service-panel" aria-labelledby="deletion-status">
        <h2 id="deletion-status">Request status</h2>
        {state.status === 'checking' ? (
          <p role="status">Checking your sign-in…</p>
        ) : state.status === 'error' || outage ? (
          <Alert tone="warning" actions={<Button onClick={retry}>Check sign-in</Button>}>
            CMA could not verify your sign-in.
          </Alert>
        ) : !signedIn ? (
          <>
            <p>
              Sign in as the account owner and open Account deletion from the account menu to view
              an existing request.
            </p>
            <Button variant="primary" onClick={signInToCma}>
              Sign in
            </Button>
          </>
        ) : sessionReadSignal.aborted ? (
          <p role="status">Checking your sign-in…</p>
        ) : client ? (
          <ReceiptReader
            key={state.user.id}
            client={client}
            sessionSignal={sessionReadSignal}
            onSignIn={signInToCma}
          />
        ) : (
          <Alert tone="warning">Account deletion status is unavailable.</Alert>
        )}
      </section>
    </main>
  );
}

function ReceiptReader({
  client,
  sessionSignal,
  onSignIn,
}: {
  readonly client: StatusReader;
  readonly sessionSignal: AbortSignal;
  readonly onSignIn: () => void;
}) {
  const [attempt, setAttempt] = useState(0);
  const [result, setResult] = useState<{ attempt: number; reading: Reading }>();
  const reading = result?.attempt === attempt ? result.reading : undefined;
  useEffect(() => {
    const controller = new AbortController();
    const signal = AbortSignal.any([controller.signal, sessionSignal]);
    const publish = (next: Reading) => {
      if (!signal.aborted) setResult({ attempt, reading: next });
    };
    void client.status({ signal }).then(
      (receipt) => publish({ kind: 'receipt', receipt }),
      (error: unknown) => publish(readFailure(error)),
    );
    return () => controller.abort();
  }, [attempt, client, sessionSignal]);

  return (
    <>
      {reading?.kind === 'receipt' ? (
        <ReceiptProgress receipt={reading.receipt} />
      ) : reading?.kind === 'absent' ? (
        <p role="status">There’s no account deletion request on record.</p>
      ) : reading?.kind === 'owner_required' ? (
        <Alert tone="warning" actions={<Button onClick={onSignIn}>Sign in</Button>}>
          A verified account owner session is required to see deletion status.
        </Alert>
      ) : reading?.kind === 'unavailable' ? (
        <Alert tone="warning">Deletion status could not be loaded. Try refreshing.</Alert>
      ) : (
        <p role="status">Checking for a deletion request…</p>
      )}
      <Button
        variant="outline"
        aria-disabled={reading === undefined}
        onClick={() => {
          if (reading) setAttempt((value) => value + 1);
        }}
      >
        Refresh status
      </Button>
    </>
  );
}

function readFailure(error: unknown): Reading {
  if (error instanceof ApiError) {
    if (error.status === 404 && error.code === 'account_deletion_not_found')
      return { kind: 'absent' };
    if (error.status === 401 || error.status === 403) return { kind: 'owner_required' };
  }
  return { kind: 'unavailable' };
}

const cleanupSteps = {
  inventory: 'Identify account data',
  retire_sandboxes: 'Retire Sandboxes',
  release_homes: 'Remove stored Workspace files',
  erase_records: 'Remove account records',
  erase_objects: 'Remove saved document files',
  revoke_credentials: 'Revoke CMA-managed credentials',
  verify_no_residue: 'Check for remaining data',
} satisfies Record<AccountDeletionReceipt['step'], string>;

const receiptStatus: Record<AccountDeletionReceipt['status'], string> = {
  running: 'Cleanup in progress',
  blocked: 'Cleanup is blocked',
  completed: 'Cleanup reported complete',
};

const receiptDate = new Intl.DateTimeFormat(undefined, {
  dateStyle: 'medium',
  timeStyle: 'short',
});

function ReceiptTime({ value }: { readonly value: string }) {
  const time = new Date(value);
  return Number.isFinite(time.valueOf()) ? (
    <time dateTime={time.toISOString()}>{receiptDate.format(time)}</time>
  ) : (
    'Unavailable'
  );
}

function ReceiptProgress({ receipt }: { readonly receipt: AccountDeletionReceipt }) {
  const completed = new Set(receipt.steps.map(({ step }) => step));
  const steps = (Object.keys(cleanupSteps) as AccountDeletionReceipt['step'][]).map(
    (step): ProvisioningStep => {
      const label = cleanupSteps[step];
      if (completed.has(step)) return { label, status: 'Done' };
      if (step === receipt.step && receipt.status === 'blocked') {
        return { label, status: "Didn't work" };
      }
      if (step === receipt.step && receipt.status === 'running') {
        return { label, status: 'In progress' };
      }
      return { label, status: 'Waiting' };
    },
  );
  return (
    <>
      <Alert
        tone={receipt.status === 'blocked' ? 'warning' : 'info'}
        title={receiptStatus[receipt.status]}
      />
      <dl>
        <dt>Requested</dt>
        <dd>
          <ReceiptTime value={receipt.requested_at} />
        </dd>
        <dt>Recorded deadline</dt>
        <dd>
          <ReceiptTime value={receipt.deadline_at} />
        </dd>
        {receipt.completed_at && (
          <>
            <dt>Completed</dt>
            <dd>
              <ReceiptTime value={receipt.completed_at} />
            </dd>
          </>
        )}
      </dl>
      <ProvisioningProgress title="Cleanup steps" steps={steps} />
    </>
  );
}
