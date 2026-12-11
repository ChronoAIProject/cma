import type { ComponentProps, ReactNode } from 'react';
import { PageHeader } from './PageHeader';
import styles from './PageShell.module.css';

type PageShellProps = Pick<
  ComponentProps<typeof PageHeader>,
  'title' | 'breadcrumb' | 'badge' | 'description' | 'actions'
> & { readonly children: ReactNode };

/** Use inside the surface's main landmark. This element owns its vertical scroll. */
export function PageShell({ children, ...header }: PageShellProps) {
  return (
    <div className={styles.pageShellScroll}>
      <div className={styles.pageShellColumn}>
        <PageHeader {...header} wrapIdentity />
        {children}
      </div>
    </div>
  );
}
