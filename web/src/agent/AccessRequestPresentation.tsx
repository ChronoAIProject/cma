import type { ReactNode } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { Modal } from '../ui/Modal';
import type { AccessServiceRow } from './accessPresentation';
import styles from './AccessRequestDialog.module.css';

type Decision = 'approve' | 'deny';

export type AccessReview =
  | { readonly kind: 'approve'; readonly allowed: boolean }
  | { readonly kind: 'connect' | 'checking' | 'unlisted' | 'unavailable' | 'storage' }
  | { readonly kind: 'saving' | 'uncertain'; readonly choice: Decision };

export function AccessOutcome({ status }: { readonly status: 'succeeded' | 'denied' }) {
  return (
    <AsyncStatus as="p" live="polite" className={styles.outcome}>
      {status === 'succeeded'
        ? 'Access ready. Your Agent was notified.'
        : 'Access skipped. No new access was granted.'}
    </AsyncStatus>
  );
}

export function AccessRequestPresentation({
  review,
  rows,
  onClose,
  getReturnFocus,
  onConnect,
  onRetry,
  onDecide,
  children,
}: {
  readonly review: AccessReview;
  readonly rows: readonly AccessServiceRow[];
  readonly onClose: () => void;
  readonly getReturnFocus: () => HTMLElement | null;
  readonly onConnect: () => void;
  readonly onRetry: () => void;
  readonly onDecide: (choice: Decision) => void;
  readonly children?: ReactNode;
}) {
  const title = 'Allow service access?';
  const requested = rows.filter(({ state }) => state === 'Requested');
  const limited =
    review.kind === 'unlisted' || review.kind === 'unavailable' || review.kind === 'storage';
  const summary = limited ? undefined : requested.map(({ label }) => label).join(', ');
  const dismissible = review.kind !== 'saving';
  const footer = reviewFooter(review, onDecide, onConnect, onRetry);
  return (
    <Modal
      open
      title={title}
      onClose={onClose}
      dismissible={dismissible}
      headless
      placement={styles.surface}
      recoverFocusOnContentChange
      getReturnFocus={getReturnFocus}
    >
      <div className={styles.header}>
        <h2>{title}</h2>
        <Button
          aria-label="Close"
          icon={<IconCloseOutline16 size={16} />}
          size="responsive"
          data-initial-focus={review.kind === 'storage' ? 'true' : undefined}
          disabled={!dismissible}
          onClick={onClose}
        />
      </div>
      <div className={styles.body}>
        {summary ? (
          <>
            <p>
              Allow the Agent to use <strong>{summary}</strong> to continue its task.
            </p>
            <p className={styles.meta}>These services are shared by all Agents in this Sandbox.</p>
          </>
        ) : null}
        {limited ? <ReviewStatus review={review} service={summary} /> : null}
        <ul className={styles.services} aria-label="Services">
          {rows
            .filter(({ state }) => !limited || state !== 'Requested')
            .map(({ id, label, state }) => (
              <li key={id}>
                {state === 'Requested' ? <strong>{label}</strong> : label}
                <p className={styles.meta}>{state}</p>
              </li>
            ))}
        </ul>
        {!limited ? <ReviewStatus review={review} service={summary} /> : null}
        {children}
      </div>
      <div className={styles.footer}>{footer}</div>
    </Modal>
  );
}

function ReviewStatus({
  review,
  service,
}: {
  readonly review: AccessReview;
  readonly service?: string;
}) {
  const message = reviewMessage(review, service);
  if (!message) return null;
  const warning =
    review.kind === 'unlisted' || review.kind === 'unavailable' || review.kind === 'storage';
  return (
    <AsyncStatus as="p" live="polite" className={warning ? styles.warning : styles.notice}>
      {message}
    </AsyncStatus>
  );
}

function reviewMessage(review: AccessReview, service: string | undefined) {
  switch (review.kind) {
    case 'approve':
      return;
    case 'connect':
      return service
        ? `Connect ${service} to continue.`
        : 'Connect the requested services to continue.';
    case 'checking':
      return 'Checking service connection…';
    case 'unlisted':
      return 'This service isn’t listed for this account. No new access can be granted.';
    case 'unavailable':
      return 'Couldn’t verify service access.';
    case 'storage':
      return 'CMA can’t save your decision on this device. Close and reopen the request when storage is available.';
    case 'saving':
      return review.choice === 'deny' ? 'Skipping…' : 'Saving approval…';
    case 'uncertain':
      return review.choice === 'deny'
        ? 'Your Skip decision could not be confirmed.'
        : 'Your approval could not be confirmed.';
  }
}

function reviewFooter(
  review: AccessReview,
  decide: (choice: Decision) => void,
  connect: () => void,
  retry: () => void,
) {
  if (review.kind === 'saving') return null;
  if (review.kind === 'uncertain')
    return (
      <Button
        size="responsive"
        variant="primary"
        data-initial-focus="true"
        onClick={() => decide(review.choice)}
      >
        Retry same decision
      </Button>
    );
  return (
    <>
      <Button
        size="responsive"
        variant={review.kind === 'unlisted' ? 'outline' : 'ghost'}
        data-initial-focus={review.kind === 'storage' ? undefined : 'true'}
        disabled={review.kind === 'storage'}
        onClick={() => decide('deny')}
      >
        Skip
      </Button>
      {review.kind === 'approve' ? (
        <Button
          size="responsive"
          variant="primary"
          disabled={!review.allowed}
          onClick={() => decide('approve')}
        >
          Approve
        </Button>
      ) : null}
      {review.kind === 'connect' || review.kind === 'checking' ? (
        <Button
          size="responsive"
          variant="primary"
          disabled={review.kind === 'checking'}
          onClick={connect}
        >
          Connect services
        </Button>
      ) : null}
      {review.kind === 'unavailable' ? (
        <Button size="responsive" variant="outline" onClick={retry}>
          Retry check
        </Button>
      ) : null}
    </>
  );
}
