import type { AppRoute } from '../routing/routes';
import { LifecycleProgress } from '../sandbox/LifecycleProgress';
import { SandboxRecoveryNotice } from '../sandbox/SandboxRecoveryNotice';
import type { AgentController } from './controller';
import { Button } from '../ui/Button';

export function AgentSandboxStatus({
  observation,
  onNavigate,
  onReviewEnvironment,
}: {
  readonly observation: AgentController['progressObservation'];
  readonly onNavigate: (route: AppRoute) => void;
  readonly onReviewEnvironment?: () => void;
}) {
  if (observation === undefined) return null;
  return (
    <>
      <SandboxRecoveryNotice
        {...observation}
        onDetails={() => onNavigate({ kind: 'sandbox', sandboxId: observation.sandbox.id })}
      />
      {observation.sandbox.status === 'provisioning' ? (
        <LifecycleProgress {...observation} />
      ) : null}
      {onReviewEnvironment ? (
        <Button variant="ghost" onClick={onReviewEnvironment}>
          View cancellation options
        </Button>
      ) : null}
    </>
  );
}
