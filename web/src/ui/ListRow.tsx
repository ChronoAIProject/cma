import { useId, type ReactNode } from 'react';
import styles from './ListRow.module.css';

export function ListRow({
  title,
  description,
  leading,
  trailing,
  href,
  current,
  layout = 'inline',
}: {
  readonly title: ReactNode;
  readonly description?: ReactNode;
  readonly leading?: ReactNode;
  readonly trailing?: ReactNode;
  readonly href?: string;
  readonly current?: boolean;
  readonly layout?: 'inline' | 'stacked' | 'adaptive';
}) {
  const label = useId();
  const detail = useId();
  const frame = {
    inline: styles.listRowFrame,
    stacked: styles.listRowStacked,
    adaptive: styles.listRowAdaptive,
  }[layout];
  const content = (
    <>
      {leading && (
        <span className={styles.listRowIcon} aria-hidden="true">
          {leading}
        </span>
      )}
      <span className={styles.listRowText}>
        <span className={styles.listRowTitle} id={label}>
          {title}
        </span>
        {description && (
          <span className={styles.listRowDescription} id={detail}>
            {description}
          </span>
        )}
      </span>
    </>
  );

  return (
    <div className={frame}>
      {href === undefined ? (
        <div className={styles.listRowContent}>{content}</div>
      ) : (
        <a
          className={styles.listRowContent}
          href={href}
          aria-current={current ? 'page' : undefined}
          aria-labelledby={label}
          aria-describedby={description ? detail : undefined}
        >
          {content}
        </a>
      )}
      {trailing && <div className={styles.listRowTrailing}>{trailing}</div>}
    </div>
  );
}
