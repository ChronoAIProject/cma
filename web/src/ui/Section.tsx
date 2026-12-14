import { useId, type ReactNode } from 'react';
import styles from './Section.module.css';

export function Section({
  title,
  children,
  description,
  actions,
}: {
  readonly title: ReactNode;
  readonly children: ReactNode;
  readonly description?: ReactNode;
  readonly actions?: ReactNode;
}) {
  const heading = useId();

  return (
    <section className={styles.sectionRegion} aria-labelledby={heading}>
      <header className={styles.sectionHeader}>
        <div className={styles.sectionHeading}>
          <h2 id={heading} className={styles.sectionTitle}>
            {title}
          </h2>
          {description && <div className={styles.sectionDescription}>{description}</div>}
        </div>
        {actions && <div className={styles.sectionActions}>{actions}</div>}
      </header>
      {children}
    </section>
  );
}
