import type { useAgentAccess } from '../data/agentAccess';
import type { AppRouter } from '../routing/routes';
import { SkeletonRows } from '../ui/Skeleton';
import { AgentDetailFailure } from './AgentDetailFailure';
import { buttonClassName } from '../ui/Button';
import { PageHeader } from '../ui/PageHeader';
import { useLayoutEffect, useRef } from 'react';
import { focusTarget } from '../ui/focus';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { ResourceLink } from '../resources/ResourceLink';
import styles from '../resources/AgentInventory.module.css';

export const taskUnavailableTitle = 'Task unavailable in this account';

export function AgentAccessPending({
  access: { state, retry, retrying },
  taskUnavailable = false,
  onNavigate,
}: {
  readonly access: Pick<ReturnType<typeof useAgentAccess>, 'state' | 'retry' | 'retrying'>;
  readonly taskUnavailable?: boolean;
  readonly onNavigate: AppRouter['navigate'];
}) {
  if (taskUnavailable) return <UnavailableTask onNavigate={onNavigate} />;
  if (state.status === 'error' && !retrying)
    return (
      <AgentDetailFailure
        onRetry={retry}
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

function UnavailableTask({ onNavigate }: { readonly onNavigate: AppRouter['navigate'] }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useDocumentTitle(taskUnavailableTitle, 'task');
  useLayoutEffect(() => focusTarget(heading.current, { preventScroll: true }), []);
  return (
    <section className={styles.inventory} aria-labelledby="unavailable-task-title">
      <div className={styles.header}>
        <PageHeader
          title={taskUnavailableTitle}
          headingId="unavailable-task-title"
          headingRef={heading}
        />
      </div>
      <div className={styles.body}>
        <ResourceLink
          className={buttonClassName('primary', 'responsive', false, styles.action)}
          route={{ kind: 'inventory' }}
          onNavigate={(route) => onNavigate(route, { replace: true })}
        >
          Go to Personal
        </ResourceLink>
      </div>
    </section>
  );
}
