import type { AppRoute } from '../routing/routes';
import { LifecycleProgress } from '../sandbox/LifecycleProgress';
import { SandboxRecoveryNotice } from '../sandbox/SandboxRecoveryNotice';
import type { AgentController } from './controller';
import { Button } from '../ui/Button';

export function AgentSandboxStatus({
  observation,
  actionsDisabled,
  onNavigate,
  onReviewEnvironment,
}: {
  readonly observation: AgentController['progressObservation'];
  readonly actionsDisabled: boolean;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onReviewEnvironment?: () => void;
}) {
  if (observation === undefined) return null;
  return (
    <>
      <SandboxRecoveryNotice
        {...observation}
        actionsDisabled={actionsDisabled}
        onDetails={() => onNavigate({ kind: 'sandbox', sandboxId: observation.sandbox.id })}
      />
      {observation.sandbox.status === 'provisioning' ? (
        <LifecycleProgress {...observation} />
      ) : null}
      {onReviewEnvironment ? (
        <Button variant="ghost" disabled={actionsDisabled} onClick={onReviewEnvironment}>
          View cancellation options
        </Button>
      ) : null}
    </>
  );
}
