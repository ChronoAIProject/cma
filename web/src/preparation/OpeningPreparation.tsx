import type { ReactNode } from 'react';
import type { AgentLifecycleOperationView } from '../api/client';
import { PreparationView, type PreparationMotionContext } from './PreparationView';
import { derivePreparationView } from './preparationPresentation';

export function OpeningPreparation({
  opening,
  observed,
  failure,
  motion,
  actions,
}: {
  readonly opening: AgentLifecycleOperationView;
  readonly observed?: AgentLifecycleOperationView;
  readonly failure?: string;
  readonly motion: PreparationMotionContext & { readonly requestKey?: string };
  readonly actions?: ReactNode;
}) {
  return (
    <section className="agent-surface agent-preparation">
      <PreparationView
        model={derivePreparationView({
          receipt: { id: opening.id },
          operation: observed ?? (failure ? undefined : opening),
          agentId: opening.agent_id,
          readError: failure,
        })}
        motion={{
          ...motion,
          requestKey: motion.requestKey ?? opening.id,
          agentId: opening.agent_id,
        }}
        actions={actions}
      />
    </section>
  );
}

export function openingPreparationFallback(
  opening: AgentLifecycleOperationView | undefined,
  motion: PreparationMotionContext,
) {
  return opening ? <OpeningPreparation opening={opening} motion={motion} /> : undefined;
}
