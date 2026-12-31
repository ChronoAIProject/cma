import { AsyncStatus } from '../ui/AsyncStatus';
import { useState } from 'react';
import { Button } from '../ui/Button';
import { AgentMascot } from '../brand/AgentMascot';
import type { AgentController } from './controller';
import { isAgentAccessIssue } from './controllerError';
import type { StopStep } from './transport/stopOutcome';
import { AgentRequestCooldownNotice } from './agentRequestCooldown';
import { useProvisioningClock } from '../create/useProvisioningClock';
import { useRetryCooldown } from '../ui/useRetryCooldown';
import './AgentStatusPanel.css';
import styles from './PendingRequestPanel.module.css';

const stopActionLabels: Record<StopStep['action'], string> = {
  check: 'Check status',
  send: 'Try stopping again',
};
const stopAvailable = 'You can try stopping again now.';

export function PendingRequestPanel({
  controller,
  unavailable,
  starting,
  stop,
}: {
  readonly controller: Pick<
    AgentController,
    | 'pendingMessage'
    | 'pendingControl'
    | 'pendingInterruption'
    | 'actionError'
    | 'checkingInputReceipt'
    | 'inputCoolingDown'
    | 'pending'
    | 'inputAvailability'
    | 'recoverPending'
  >;
  readonly unavailable: boolean;
  readonly starting: boolean;
  readonly stop?: StopStep;
}) {
  const [copy, setCopy] = useState<'idle' | 'copying' | 'copied' | 'failed'>('idle');
  const message = controller.pendingMessage;
  const checking = controller.checkingInputReceipt;
  const stopWaiting = useRetryCooldown(stop?.retryAt);
  const now = useProvisioningClock(stopWaiting);
  const recover =
    checking && !controller.pendingControl ? null : (
      <Button
        variant="primary"
        size="sm"
        disabled={
          unavailable ||
          (controller.inputCoolingDown && !controller.pendingControl) ||
          controller.pending !== undefined ||
          stopWaiting ||
          (starting && !controller.inputAvailability.allowed)
        }
        onClick={() =>
          void (stop ? controller.recoverPending?.(stop.action) : controller.recoverPending?.())
        }
      >
        {controller.pendingInterruption
          ? 'Try again'
          : stop
            ? stopActionLabels[stop.action]
            : 'Recover pending request'}
      </Button>
    );
  if (controller.pendingInterruption)
    return (
      <div className="agent-pending-panel__actions" role="alert">
        <p className="message__delivery">
          {isAgentAccessIssue(controller.actionError)
            ? controller.actionError
            : 'We couldn’t confirm your new message. Your draft is saved.'}
        </p>
        {recover}
      </div>
    );
  if (stop)
    return (
      <div className={`agent-pending-panel__actions ${styles.stop}`}>
        {/* The button comes first so that it stays in place when the text changes. */}
        {recover}
        {stop.retryAt === undefined ? null : (
          <AgentRequestCooldownNotice
            message={
              stopWaiting
                ? `The server is busy. You can try stopping again in ${Math.max(1, Math.ceil((stop.retryAt - now) / 1000))}s.`
                : stopAvailable
            }
            announcement={
              stopWaiting ? 'The server is busy. You can try stopping again soon.' : stopAvailable
            }
          />
        )}
      </div>
    );
  return (
    <section className="agent-pending-panel" aria-label="Pending request">
      <span className="agent-pending-panel__icon" aria-hidden="true">
        <AgentMascot visual={{ action: 'idea', label: 'Pending request' }} size={48} decorative />
      </span>
      <div className="agent-pending-panel__body">
        <div role="alert">
          <h2>
            {checking
              ? 'Checking your message receipt'
              : message !== undefined
                ? 'We can’t confirm this message arrived'
                : 'We can’t confirm this response action'}
          </h2>
          <p>
            {checking
              ? 'Checking the receipt for your previous message.'
              : message !== undefined
                ? 'Your message is awaiting confirmation. Recover it before sending another message.'
                : 'Your response action is awaiting confirmation.'}
          </p>
          {!checking ? (
            <p>This doesn’t mean it failed. Recovery may send the same request again.</p>
          ) : null}
        </div>
        <div className="agent-pending-panel__actions">
          {recover}
          {message !== undefined ? (
            <Button
              variant="outline"
              size="sm"
              disabled={copy === 'copying'}
              onClick={() => {
                setCopy('copying');
                void (async () => {
                  try {
                    await navigator.clipboard.writeText(message);
                    setCopy('copied');
                  } catch {
                    setCopy('failed');
                  }
                })();
              }}
            >
              Copy message
            </Button>
          ) : null}
        </div>
        {copy === 'copied' ? <AsyncStatus kind="complete" message="Message copied." /> : null}
        {copy === 'failed' ? (
          <div>
            <AsyncStatus
              kind="refresh"
              message="Copy was unavailable. Select and copy your message below."
            />
            <textarea aria-label="Message to copy" readOnly value={message} />
          </div>
        ) : null}
      </div>
    </section>
  );
}
