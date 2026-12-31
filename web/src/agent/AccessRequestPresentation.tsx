import {
  useCallback,
  useLayoutEffect,
  useRef,
  type ReactNode,
  type ComponentProps,
  type Ref,
  type RefObject,
} from 'react';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { Modal } from '../ui/Modal';
import { recoverFocus } from '../ui/plate';
import { ServicePicker } from '../profiles/pickers/ServicePicker';
import type { AccessServiceScope } from './accessPresentation';
import type { useScopeConnections } from './scopeConnections';
import styles from './AccessRequestDialog.module.css';

type Decision = 'approve' | 'deny';

export function LegacyConnectionStatus({
  preflight,
  onConnect,
}: {
  readonly preflight: Pick<
    ReturnType<typeof useScopeConnections>,
    'checking' | 'needsConnection' | 'error' | 'retry'
  >;
  readonly onConnect: () => void;
}) {
  if (preflight.checking)
    return (
      <AsyncStatus as="p" live="polite">
        Checking service connections…
      </AsyncStatus>
    );
  if (preflight.needsConnection)
    return (
      <>
        <p>Connect the selected services before approving access.</p>
        <Button onClick={onConnect}>Connect services</Button>
      </>
    );
  if (preflight.error)
    return (
      <>
        <p role="alert">{preflight.error}</p>
        <Button onClick={preflight.retry}>Retry connection check</Button>
      </>
    );
  return null;
}

export function AdditionalAccessServices({
  agentId,
  value,
  excluded,
  ...picker
}: Pick<ComponentProps<typeof ServicePicker>, 'catalog' | 'value' | 'onChange' | 'disabled'> & {
  readonly agentId: string;
  readonly excluded: readonly string[];
}) {
  return (
    <ServicePicker
      {...picker}
      catalogView="requestable"
      catalogScope={agentId}
      excluded={excluded}
      value={value.filter((id) => !excluded.includes(id))}
      help="Choose additional services for this task."
    />
  );
}

export type AccessReview =
  | { readonly kind: 'approve'; readonly allowed: boolean }
  | { readonly kind: 'unlisted'; readonly message?: string }
  | { readonly kind: 'connect' | 'checking' | 'unavailable' | 'storage' }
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

export function AccessReviewEntry({
  buttonRef,
  kind,
  onOpen,
}: {
  readonly buttonRef: RefObject<HTMLButtonElement | null>;
  readonly kind: 'approval' | 'connection' | 'retry';
  readonly onOpen: () => void;
}) {
  const attach = useCallback(
    (button: HTMLButtonElement | null) => {
      buttonRef.current = button;
      if (!button) return;
      const heading = button.closest('main')?.querySelector('h1');
      const document = button.ownerDocument;
      return () => {
        buttonRef.current = null;
        if (document.activeElement !== button) return;
        queueMicrotask(() => {
          if (!button.isConnected && document.activeElement === document.body) {
            recoverFocus(heading, { preventScroll: true });
          }
        });
      };
    },
    [buttonRef],
  );
  return (
    <Alert
      tone="info"
      actions={
        <Button ref={attach} size={kind === 'connection' ? 'responsive' : 'sm'} onClick={onOpen}>
          {kind === 'connection'
            ? 'Connect services'
            : kind === 'retry'
              ? 'Check approval'
              : 'Review access request'}
        </Button>
      }
    >
      {kind === 'connection'
        ? 'Connect services to apply the saved access.'
        : kind === 'retry'
          ? 'Approval could not be confirmed.'
          : 'Your Agent requested additional service access.'}
    </Alert>
  );
}

export function AccessRequestPresentation({
  review,
  scope,
  onClose,
  getReturnFocus,
  onConnect,
  onRetry,
  onDecide,
  children,
}: {
  readonly review: AccessReview;
  readonly scope: AccessServiceScope;
  readonly onClose: () => void;
  readonly getReturnFocus: () => HTMLElement | null;
  readonly onConnect: () => void;
  readonly onRetry: () => void;
  readonly onDecide: (choice: Decision) => void;
  readonly children?: ReactNode;
}) {
  const title = scope.missingServices?.title ?? 'Allow service access?';
  const limited =
    review.kind === 'unlisted' || review.kind === 'unavailable' || review.kind === 'storage';
  const summary = limited ? undefined : scope.additions.map(({ label }) => label).join(', ');
  const closeButton = useRef<HTMLButtonElement>(null);
  const retryButton = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    if (review.kind === 'saving') recoverFocus(closeButton.current, { preventScroll: true });
    if (review.kind === 'uncertain') recoverFocus(retryButton.current, { preventScroll: true });
  }, [review.kind]);
  return (
    <Modal
      open
      title={title}
      onClose={onClose}
      headless
      placement={styles.surface}
      recoverFocusOnContentChange
      getReturnFocus={getReturnFocus}
    >
      <div className={styles.header}>
        <h2>{title}</h2>
        <Button
          ref={closeButton}
          aria-label="Close"
          icon={<IconCloseOutline16 size={16} />}
          size="responsive"
          data-initial-focus={
            review.kind === 'storage' || review.kind === 'saving' ? 'true' : undefined
          }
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
        {limited ? <ReviewStatus review={review} /> : null}
        <AccessScopeReview scope={scope} />
        {!limited ? <ReviewStatus review={review} service={summary} /> : null}
        {children}
      </div>
      <div className={styles.footer}>
        <ReviewFooter
          review={review}
          decide={onDecide}
          connect={onConnect}
          retry={onRetry}
          retryButton={retryButton}
        />
      </div>
    </Modal>
  );
}

export function AccessReachStatus({
  checking,
  notice,
}: {
  readonly checking: boolean;
  readonly notice?: string;
}) {
  const message = checking ? 'Checking current access…' : notice;
  return message ? (
    <AsyncStatus as="p" live="polite">
      {message}
    </AsyncStatus>
  ) : null;
}

export function AccessScopeReview({ scope }: { readonly scope: AccessServiceScope }) {
  return (
    <>
      {scope.additions.length > 0 ? (
        <ul className={styles.services} aria-label="Services to approve">
          {scope.additions.map(({ id, label, state }) => (
            <li key={id}>
              <strong>{label}</strong>
              <p className={styles.meta}>{state}</p>
            </li>
          ))}
        </ul>
      ) : null}
      {scope.unchanged.length > 0 ? (
        <details>
          <summary>Already granted ({scope.unchanged.length})</summary>
          <ul className={styles.services} aria-label="Already granted services">
            {scope.unchanged.map(({ id, label }) => (
              <li key={id}>{label}</li>
            ))}
          </ul>
        </details>
      ) : null}
    </>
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
      return (
        review.message ??
        'This service isn’t listed for this account. No new access can be granted.'
      );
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

function ReviewFooter({
  review,
  decide,
  connect,
  retry,
  retryButton,
}: {
  readonly review: AccessReview;
  readonly decide: (choice: Decision) => void;
  readonly connect: () => void;
  readonly retry: () => void;
  readonly retryButton: Ref<HTMLButtonElement>;
}) {
  if (review.kind === 'saving') return null;
  if (review.kind === 'uncertain')
    return (
      <Button
        ref={retryButton}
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
