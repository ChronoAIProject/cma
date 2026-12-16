import frame from './PreparationFrame.module.css';
import type { ReactNode } from 'react';
import type { AgentLifecycleOperationView } from '../api/client';
import { PreparationView, type PreparationMotionContext } from './PreparationView';
import { derivePreparationView } from './preparationPresentation';
import type { PreparationDisclosure } from './usePreparationDisclosure';

export function OpeningPreparation({
  opening,
  observed,
  failure,
  motion,
  actions,
  disclosure,
  composerHeight,
}: {
  readonly opening: AgentLifecycleOperationView;
  readonly observed?: AgentLifecycleOperationView;
  readonly failure?: string;
  readonly motion: PreparationMotionContext & { readonly requestKey?: string };
  readonly actions?: ReactNode;
  readonly disclosure?: PreparationDisclosure;
  readonly composerHeight?: number;
}) {
  return (
    <section className={`agent-surface agent-preparation ${frame.host}`}>
      <PreparationView
        framed
        composerHeight={composerHeight}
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
        disclosure={disclosure}
      />
    </section>
  );
}

export function openingPreparationFallback(
  opening: AgentLifecycleOperationView | undefined,
  motion: PreparationMotionContext,
  disclosure: PreparationDisclosure,
  composerHeight?: number,
) {
  return opening ? (
    <OpeningPreparation
      opening={opening}
      motion={motion}
      disclosure={disclosure}
      composerHeight={composerHeight}
    />
  ) : undefined;
}
