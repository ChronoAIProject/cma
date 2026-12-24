import styles from './LifecycleProgress.module.css';
import { Presence } from '../ui/Presence';
import { useEffect, useState, type ReactElement } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import type { SandboxDetail } from '../api/types';
import type { CmaWebClient } from '../api/client';
import { useCmaClient } from '../api/context';
import { SandboxActivity } from './SandboxActivity';
import { sandboxCheckpointCaptureHeld } from './lifecycle';
import {
  sandboxCurrentOperationResult,
  sandboxHasParkedRuntimeUpdate,
} from '../vocabulary/parkedRuntimeUpdate';
import {
  environmentActivityLabel,
  lifecycleStageCopy,
  sandboxProgressCopy as copy,
} from '../vocabulary/sandboxProgress';
import summary from './LaunchSummary.module.css';

export function elapsedDuration(startedAt: string, now: number): string | undefined {
  const start = Date.parse(startedAt);
  if (!Number.isFinite(start)) return undefined;
  const seconds = Math.max(0, Math.floor((now - start) / 1000));
  const minutes = Math.floor(seconds / 60);
  return minutes >= 60
    ? `${Math.floor(minutes / 60)}h ${minutes % 60}m ${seconds % 60}s`
    : `${minutes}m ${seconds % 60}s`;
}

export function LifecycleProgress({
  sandbox,
  observedAt,
  agentNames,
  stale = false,
  compact = false,
  client: suppliedClient,
  summaryRef,
  browseHistory = false,
}: {
  readonly sandbox: SandboxDetail;
  readonly observedAt?: string;
  readonly agentNames?: ReadonlyMap<string, string>;
  readonly stale?: boolean;
  readonly compact?: boolean;
  readonly client?: CmaWebClient;
  readonly summaryRef?: (element: HTMLElement | null) => void;
  readonly browseHistory?: boolean;
}) {
  const contextClient = useCmaClient();
  const client = suppliedClient ?? contextClient;
  const operation = sandbox.lifecycle?.operation;
  const parked = sandboxHasParkedRuntimeUpdate(sandbox);
  const result = parked
    ? sandbox.lifecycle?.result
    : sandboxCurrentOperationResult(sandbox.lifecycle);
  const startedAt = result?.startedAt;
  const hasClock = operation !== undefined && startedAt !== undefined;
  const [now, setNow] = useState(Date.now);
  const [detailsOpen, setDetailsOpen] = useState(false);
  useEffect(() => {
    if (!hasClock) return;
    const tick = () => {
      if (!document.hidden) setNow(Date.now());
    };
    tick();
    const timer = setInterval(tick, 1000);
    document.addEventListener('visibilitychange', tick);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', tick);
    };
  }, [hasClock]);
  const elapsed = hasClock ? elapsedDuration(startedAt, now) : undefined;
  const present = (details: ReactElement) => {
    if (!compact) return details;
    return (
      <>
        <div className={summary.launchSummary}>
          <span aria-live="polite">{environmentActivityLabel(sandbox)}</span>
          {elapsed === undefined ? null : (
            <span>
              {copy.elapsed}: {elapsed}
            </span>
          )}
          <Button
            placement={summary.detailsPlacement}
            size="sm"
            variant="outline"
            aria-haspopup="dialog"
            onClick={() => setDetailsOpen(true)}
          >
            {copy.activity}
          </Button>
        </div>
        {parked ? <p>{copy.parked}</p> : null}
        {stale && !detailsOpen ? (
          <AsyncStatus as="p" live="polite">
            {copy.disconnected}
          </AsyncStatus>
        ) : null}
        {/* Keep the same activity observation when the visitor opens or closes the dialog. */}
        <Modal
          keepMounted
          open={detailsOpen}
          onClose={() => setDetailsOpen(false)}
          title="Sandbox progress"
        >
          {details}
        </Modal>
      </>
    );
  };
  const hasOperation = operation !== undefined || parked;
  const activity = (
    <SandboxActivity
      client={client}
      sandboxId={sandbox.id}
      agentNames={agentNames}
      settled={!hasOperation && ['paused', 'retired', 'failed'].includes(sandbox.status)}
      parked={parked}
      browseHistory={browseHistory}
    />
  );
  if (!hasOperation) {
    const hasProviderPersistence = sandboxCheckpointCaptureHeld(sandbox);
    if (sandbox.status === 'active' && !hasProviderPersistence) return null;
    return present(
      <section className={styles['lifecycle-progress']} aria-label="Sandbox progress">
        <p
          id={summaryRef ? 'progress' : undefined}
          ref={summaryRef}
          tabIndex={summaryRef ? -1 : undefined}
          className={[styles['lifecycle-progress__stage'], 'lifecycle-progress__stage'].join(' ')}
        >
          {environmentActivityLabel(sandbox)}
        </p>
        {hasProviderPersistence ? <p>{copy.savedHome}</p> : null}
        {activity}
      </section>,
    );
  }
  const stage = operation === undefined ? undefined : lifecycleStageCopy[operation.phase];
  return present(
    <section className={styles['lifecycle-progress']} aria-label="Sandbox progress">
      <p
        className={[styles['lifecycle-progress__stage'], 'lifecycle-progress__stage'].join(' ')}
        aria-live="polite"
      >
        {environmentActivityLabel(sandbox)}
      </p>
      <p>{parked ? copy.parked : stage?.detail}</p>
      <div className={styles['lifecycle-progress__readings']}>
        {elapsed === undefined ? null : (
          <span>
            {copy.elapsed}: {elapsed}
          </span>
        )}
        {observedAt === undefined ? null : (
          <span>
            {copy.checked}:{' '}
            <time dateTime={observedAt}>{new Date(observedAt).toLocaleTimeString()}</time>
          </span>
        )}
      </div>
      <Presence>{stale ? <p role="status">{copy.disconnected}</p> : null}</Presence>
      <p>{parked ? 'No Sandbox operation is in progress.' : copy.background}</p>
      {activity}
      <details>
        <summary id={summaryRef ? 'progress' : undefined} ref={summaryRef}>
          {copy.activity}
        </summary>
        {startedAt === undefined || !Number.isFinite(Date.parse(startedAt)) ? null : (
          <p>
            {copy.started}: <time dateTime={startedAt}>{new Date(startedAt).toLocaleString()}</time>
          </p>
        )}
        {parked || stage !== undefined ? (
          <ol>
            <li aria-current="step">
              <span>{parked ? copy.parkedStage : stage?.label}</span>
              <span>{stale || parked ? 'Last confirmed stage' : 'In progress'}</span>
            </li>
          </ol>
        ) : null}
      </details>
    </section>,
  );
}
