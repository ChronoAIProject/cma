import { useId, type ReactNode } from 'react';
import styles from './Section.module.css';

export function Section({
  title,
  children,
  description,
  actions,
  headingLevel: Heading = 'h2',
}: {
  readonly title: ReactNode;
  readonly children: ReactNode;
  readonly description?: ReactNode;
  readonly actions?: ReactNode;
  readonly headingLevel?: 'h2' | 'h3' | 'h4';
}) {
  const heading = useId();

  return (
    <section className={styles.sectionRegion} aria-labelledby={heading}>
      <header className={styles.sectionHeader}>
        <div className={styles.sectionHeading}>
          <Heading id={heading} className={styles.sectionTitle}>
            {title}
          </Heading>
          {description && <div className={styles.sectionDescription}>{description}</div>}
        </div>
        {actions && <div className={styles.sectionActions}>{actions}</div>}
      </header>
      {children}
    </section>
  );
}
