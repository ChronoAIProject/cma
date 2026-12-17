import { focusTarget } from '../ui/focus';
import { useLayoutEffect, useRef } from 'react';
import { Button } from '../ui/Button';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { RetryNotice } from './RetryNotice';
import styles from './AgentSurfaceStates.module.css';
import './Agent.css';

export function AgentDetailFailure({
  onRetry,
  onBack,
  retryAt,
  message,
}: {
  readonly onRetry: () => void;
  readonly onBack: () => void;
  readonly retryAt?: number;
  readonly message?: string;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  const retrying = retryAt !== undefined;
  useDocumentTitle(undefined);
  useLayoutEffect(() => {
    focusTarget(heading.current, { preventScroll: true });
  }, [retrying]);
  return (
    <section className={`agent-surface ${styles.failure}`}>
      <div>
        <div role={retrying ? 'status' : 'alert'}>
          <h1 ref={heading} tabIndex={-1}>
            {retrying ? 'Opening Agent' : 'Agent unavailable'}
          </h1>
          {message ? <p>{message}</p> : null}
        </div>
        {retryAt === undefined ? null : <RetryNotice at={retryAt} />}
        <div className="console__empty-actions">
          <Button variant="outline" onClick={onRetry} disabled={retrying}>
            Try again
          </Button>
          <Button onClick={onBack}>Back to Agents</Button>
        </div>
      </div>
    </section>
  );
}
