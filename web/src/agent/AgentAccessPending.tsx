import type { useAgentAccess } from '../data/agentAccess';
import type { AppRoute } from '../routing/routes';
import { SkeletonRows } from '../ui/Skeleton';
import { AgentDetailFailure } from './AgentDetailFailure';

export function AgentAccessPending({
  access: { state, reload, retrying },
  onNavigate,
}: {
  readonly access: Pick<ReturnType<typeof useAgentAccess>, 'state' | 'reload' | 'retrying'>;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  if (state.status === 'error' && !retrying)
    return (
      <AgentDetailFailure
        onRetry={reload}
        onBack={() => onNavigate({ kind: 'inventory' })}
        retryAt={state.retryAt}
      />
    );
  return (
    <section className="console__empty" aria-busy="true">
      <h1>Opening Agent</h1>
      <SkeletonRows rows={3} label="Opening Agent" />
    </section>
  );
}
