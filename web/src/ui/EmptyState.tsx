import type { ReactNode } from 'react';
import styles from './EmptyState.module.css';

export function EmptyState({
  title,
  description,
  action,
}: {
  readonly title: string;
  readonly description?: ReactNode;
  readonly action?: ReactNode;
}) {
  return (
    <div className={styles.emptyState}>
      <div className={styles.emptyStateCopy}>
        <p className={styles.emptyStateTitle}>{title}</p>
        {description && <div className={styles.emptyStateDescription}>{description}</div>}
      </div>
      {action}
    </div>
  );
}
