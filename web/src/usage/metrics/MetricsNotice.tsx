import { useContext, useEffect, useState, type Ref } from 'react';
import { signInPath } from '../../auth/nyxid';
import { classifyReturnTarget } from '../../auth/returnTarget';
import { Alert } from '../../ui/Alert';
import { Button, buttonClassName } from '../../ui/Button';
import type { MetricsFailure } from './failure';
import { UsageReportOwnerContext } from './reportOwner';
import { beginSignIn } from '../../state/signIn';
import { retainUsageSelectionForSignIn } from '../../state/usageSelection';

export function MetricsNotice({
  failure,
  onRetry,
  retryLabel = 'Retry usage',
  retryButtonRef,
  signInLinkRef,
}: {
  readonly failure?: MetricsFailure;
  readonly onRetry: () => void;
  readonly retryLabel?: string;
  readonly retryButtonRef?: Ref<HTMLButtonElement>;
  readonly signInLinkRef?: Ref<HTMLAnchorElement>;
}) {
  const { principal } = useContext(UsageReportOwnerContext);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!failure?.retryAt) return;
    const timer = setTimeout(
      () => setNow(Date.now()),
      Math.max(0, Math.min(2147483647, failure.retryAt - Date.now())),
    );
    return () => clearTimeout(timer);
  }, [failure]);
  if (!failure) return null;
  if (failure.signInRequired) {
    const destination = classifyReturnTarget(window.location.pathname);
    return (
      <Alert tone="warning" title={failure.title}>
        <p>{failure.message}</p>
        <a
          ref={signInLinkRef}
          className={buttonClassName('outline', 'sm')}
          href={signInPath(destination.kind === 'reject' ? undefined : destination.target)}
          onClick={() => {
            beginSignIn();
            retainUsageSelectionForSignIn(principal);
          }}
        >
          Sign in again
        </a>
      </Alert>
    );
  }
  const waiting = failure.retryAt !== undefined && failure.retryAt > now;
  return (
    <Alert tone="error" title={failure.title}>
      <p>{failure.message}</p>
      <Button ref={retryButtonRef} variant="outline" size="sm" disabled={waiting} onClick={onRetry}>
        {waiting ? 'Waiting to retry' : failure.expired ? 'Refresh usage report' : retryLabel}
      </Button>
    </Alert>
  );
}
