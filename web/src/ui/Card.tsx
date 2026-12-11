import type { ReactNode } from 'react';
import styles from './Card.module.css';

export function Card({
  children,
  layout = 'body',
  placement,
}: {
  readonly children: ReactNode;
  readonly layout?: 'body' | 'list';
  /** The owning surface may reserve a fixed size for its async content. */
  readonly placement?: string;
}) {
  return (
    <div
      className={[
        styles.cardSurface,
        styles[layout === 'body' ? 'cardBody' : 'cardList'],
        placement,
      ]
        .filter(Boolean)
        .join(' ')}
    >
      {children}
    </div>
  );
}
