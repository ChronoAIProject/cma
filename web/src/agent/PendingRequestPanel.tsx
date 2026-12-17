import { AsyncStatus } from '../ui/AsyncStatus';
import { useState } from 'react';
import { Button } from '../ui/Button';
import { AgentMascot } from '../brand/AgentMascot';
import type { AgentController } from './controller';
import { isAgentAccessIssue } from './controllerError';
import './AgentStatusPanel.css';

export function PendingRequestPanel({
  controller,
  unavailable,
  starting,
  stopRecovery = false,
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
  readonly stopRecovery?: boolean | 'check';
}) {
  const [copy, setCopy] = useState<'idle' | 'copying' | 'copied' | 'failed'>('idle');
  const message = controller.pendingMessage;
  const checking = controller.checkingInputReceipt;
  const recover =
    checking && !controller.pendingControl ? null : (
      <Button
        variant="primary"
        size="sm"
        disabled={
          unavailable ||
          (controller.inputCoolingDown && !controller.pendingControl) ||
          controller.pending !== undefined ||
          (starting && !controller.inputAvailability.allowed)
        }
        onClick={() => void controller.recoverPending?.()}
      >
        {controller.pendingInterruption
          ? 'Try again'
          : stopRecovery === 'check'
            ? 'Check status'
            : stopRecovery
              ? 'Try stopping again'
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
  if (stopRecovery) return <div className="agent-pending-panel__actions">{recover}</div>;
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
