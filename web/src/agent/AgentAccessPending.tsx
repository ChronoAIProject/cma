import type { AuthorizedRead } from '../data/authorizedTypes';
import type { AppRoute } from '../routing/routes';
import { SkeletonRows } from '../ui/Skeleton';
import { AgentDetailFailure } from './AgentDetailFailure';

export function AgentAccessPending({
  access: { state, reload },
  onNavigate,
}: {
  readonly access: { readonly state: AuthorizedRead<unknown>; readonly reload: () => void };
  readonly onNavigate: (route: AppRoute) => void;
}) {
  if (state.status === 'error')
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
