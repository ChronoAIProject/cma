import styles from './catalogue.module.css';
import type { ReactNode } from 'react';

export interface Example {
  readonly name: string;
  readonly alsoCovers?: readonly string[];
  readonly render: () => ReactNode;
}

export function Sample({
  state,
  children,
}: {
  readonly state: string;
  readonly children: ReactNode;
}) {
  return (
    <figure className={styles['catalogue-sample']} data-state={state}>
      <figcaption>{state}</figcaption>
      <div className={styles['catalogue-row']}>{children}</div>
    </figure>
  );
}
