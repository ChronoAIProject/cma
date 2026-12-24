import { useClock } from '../ui/useClock';
import { Button } from '../ui/Button';
import { AgentRequestCooldownNotice } from './agentRequestCooldown';
import type { AgentController } from './controllerTypes';
import { stopView, stopWaitText, type StopState } from './live';
import styles from './PendingRequestPanel.module.css';

/** The one step that continues a saved Stop, and the wait the server asked for. */
export function StopRecoveryPanel({
  stop,
  disabled,
  onContinue,
}: {
  readonly stop: StopState;
  readonly disabled: boolean;
  readonly onContinue?: AgentController['continueStop'];
}) {
  const next = stop.phase === 'needs_recovery' ? stopView(stop).next : undefined;
  const waiting = next?.waiting ?? false;
  const now = useClock(waiting);
  if (!next) return null;
  const { action, label, retryAt } = next;
  return (
    <div className={`agent-pending-panel__actions ${styles.stop}`}>
      {/* The button comes first so that it stays in place when the text changes. */}
      <Button
        variant="primary"
        size="sm"
        disabled={disabled || waiting}
        onClick={() => void onContinue?.(action)}
      >
        {label}
      </Button>
      {retryAt === undefined ? null : (
        <AgentRequestCooldownNotice
          {...stopWaitText(
            action,
            waiting ? Math.max(1, Math.ceil((retryAt - now) / 1000)) : undefined,
          )}
        />
      )}
    </div>
  );
}
