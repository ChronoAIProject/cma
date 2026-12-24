import { Button } from '../ui/Button';
import { AgentMascot } from '../brand/AgentMascot';
import type { AgentController } from './controller';
import './AgentStatusPanel.css';

/** An approval or a Stop without an answer. A message says itself what became of it. */
export function PendingRequestPanel({
  controller,
  unavailable,
  starting,
}: {
  readonly controller: Pick<AgentController, 'pending' | 'inputAvailability' | 'recoverPending'>;
  readonly unavailable: boolean;
  readonly starting: boolean;
}) {
  return (
    <section className="agent-pending-panel" aria-label="Pending request">
      <span className="agent-pending-panel__icon" aria-hidden="true">
        <AgentMascot visual={{ action: 'idea', label: 'Pending request' }} size={48} decorative />
      </span>
      <div className="agent-pending-panel__body">
        <div role="alert">
          <h2>We can’t confirm this response action</h2>
          <p>Your response action is awaiting confirmation.</p>
          <p>This doesn’t mean it failed. Recovery may send the same request again.</p>
        </div>
        <div className="agent-pending-panel__actions">
          <Button
            variant="primary"
            size="sm"
            disabled={
              unavailable ||
              controller.pending !== undefined ||
              (starting && !controller.inputAvailability.allowed)
            }
            onClick={() => void controller.recoverPending?.()}
          >
            Recover pending request
          </Button>
        </div>
      </div>
    </section>
  );
}
