import recoveryStyles from './SandboxRecoveryNotice.module.css';
import type { SandboxDetail } from '../api/types';
import { StateDot } from '../ui/StateDot';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { Presence } from '../ui/Presence';
import { lifecycleStageCopy, sandboxProgressCopy } from '../vocabulary/sandboxProgress';
import {
  sandboxCurrentOperationResult,
  sandboxHasParkedRuntimeUpdate,
} from '../vocabulary/parkedRuntimeUpdate';
import { useRecoveryCompletion } from './useRecoveryCompletion';

function interruptionReason(sandbox: SandboxDetail): string | undefined {
  const interruption = sandbox.lifecycle?.interruption;
  if (interruption === undefined) return undefined;
  switch (interruption.cause) {
    case 'out_of_memory': {
      const gib = interruption.memoryLimitMib / 1024;
      return `The sandbox stopped because it ran out of memory. Configured memory: ${gib.toLocaleString(undefined, { maximumFractionDigits: 2 })} GiB.`;
    }
    case 'runtime_restarted':
      return 'The sandbox environment restarted unexpectedly.';
    case 'runtime_unavailable':
      return 'The sandbox stopped because of an internal error.';
  }
}

// Failure classes identify failed restoration or loss of an existing runtime.
// Ordinary pause -> retained reopen has no unexpected-interruption record.
export function sandboxRecoveryFailed(sandbox: SandboxDetail): boolean {
  return (
    sandbox.status === 'failed' &&
    ['restore_failed', 'runtime_lost'].includes(sandbox.failure?.class ?? '')
  );
}

export function SandboxRecoveryNotice({
  sandbox,
  stale = false,
  actionsDisabled = false,
  onDetails,
}: {
  readonly sandbox: SandboxDetail;
  readonly stale?: boolean;
  readonly actionsDisabled?: boolean;
  readonly onDetails?: () => void;
}) {
  const completion = useRecoveryCompletion(sandbox, stale);
  const operation = sandbox.lifecycle?.operation;
  const interruption = sandbox.lifecycle?.interruption;
  const recovering = sandbox.status === 'reviving' || operation?.opKind === 'revive_sandbox';
  const parked = sandboxHasParkedRuntimeUpdate(sandbox);
  const failed = sandboxRecoveryFailed(sandbox);
  const cause = interruptionReason(sandbox);
  const stage = operation === undefined ? undefined : lifecycleStageCopy[operation.phase];
  const result = sandboxCurrentOperationResult(sandbox.lifecycle);
  const activeCause =
    interruption !== undefined &&
    result?.startedAt !== undefined &&
    Date.parse(interruption.detectedAt) === Date.parse(result.startedAt);
  const prolonged = result?.state === 'recoverable_pending' && result.continuing;
  const title = parked
    ? sandboxProgressCopy.parkedStage
    : failed
      ? 'Sandbox recovery needs attention'
      : completion.completed
        ? 'Sandbox ready'
        : activeCause
          ? 'Recovering your sandbox'
          : 'Resuming — this can take a few minutes';
  const visible = parked || recovering || failed || completion.completed;
  return (
    <>
      <Presence>
        {visible ? (
          <section
            className={recoveryStyles['sandbox-recovery']}
            aria-label="Sandbox recovery"
            data-state={
              parked || failed ? 'failed' : completion.completed ? 'complete' : 'recovering'
            }
          >
            <div className={recoveryStyles['sandbox-recovery__icon']} aria-hidden="true">
              <StateDot
                size={10}
                state={parked || failed ? 'error' : completion.completed ? 'done' : 'ongoing'}
              />
            </div>
            <div className={recoveryStyles['sandbox-recovery__content']}>
              <p className={recoveryStyles['sandbox-recovery__title']} role="status">
                {title}
              </p>
              {((recovering && activeCause) || failed) && cause !== undefined ? (
                <p>
                  {failed ? 'Last recorded interruption: ' : ''}
                  {cause}
                </p>
              ) : null}
              {parked ? (
                <>
                  <p>{sandboxProgressCopy.parked}</p>
                  <p>Last confirmed stage: {sandboxProgressCopy.parkedStage}</p>
                </>
              ) : failed ? (
                <p role="alert">
                  Recovery could not finish. Your conversation history remains available. Review the
                  Sandbox details to recover or retire the original Sandbox.
                </p>
              ) : completion.completed ? (
                <p>Your sandbox is ready to continue.</p>
              ) : (
                <p
                  key={stage?.label}
                  className={recoveryStyles['sandbox-recovery__stage']}
                  aria-live="polite"
                >
                  {stage?.label ?? 'Waiting for the next recorded recovery stage'}
                </p>
              )}
              {recovering && prolonged && !parked ? (
                <p>
                  Resume is taking longer. Your conversation is preserved; recovery is continuing.
                </p>
              ) : null}
              {stale ? (
                <p>Reconnecting to status updates. The last confirmed stage is shown.</p>
              ) : null}
            </div>
            {onDetails === undefined || completion.completed ? null : (
              <div className={recoveryStyles['sandbox-recovery__actions']}>
                <Button variant="outline" size="sm" disabled={actionsDisabled} onClick={onDetails}>
                  Sandbox details
                </Button>
              </div>
            )}
            {completion.completed ? (
              <Button
                variant="ghost"
                size="sm"
                icon={<IconCloseOutline16 />}
                aria-label="Dismiss recovery status"
                disabled={actionsDisabled}
                onClick={completion.dismiss}
              />
            ) : null}
          </section>
        ) : null}
      </Presence>
    </>
  );
}

/**
 * The last recorded interruption once the Sandbox has recovered from it.
 *
 * While recovery is still running or has failed, the notice above already
 * names the cause, so the history stays out of the way until then.
 */
export function SandboxInterruptionHistory({ sandbox }: { readonly sandbox: SandboxDetail }) {
  const interruption = sandbox.lifecycle?.interruption;
  const recovering =
    sandbox.status === 'reviving' || sandbox.lifecycle?.operation?.opKind === 'revive_sandbox';
  if (interruption === undefined || recovering || sandboxRecoveryFailed(sandbox)) return null;
  return (
    <details className={recoveryStyles['sandbox-recovery-history']}>
      <summary>Last sandbox interruption</summary>
      <p>{interruptionReason(sandbox)}</p>
      <p>
        Detected{' '}
        <time dateTime={interruption.detectedAt}>
          {new Date(interruption.detectedAt).toLocaleString()}
        </time>
      </p>
    </details>
  );
}
