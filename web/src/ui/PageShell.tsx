import type { ComponentProps, ReactNode } from 'react';
import { PageHeader } from './PageHeader';
import styles from './PageShell.module.css';

type PageShellProps = Pick<
  ComponentProps<typeof PageHeader>,
  'title' | 'breadcrumb' | 'breadcrumbLabel' | 'badge' | 'description' | 'actions'
> & { readonly children: ReactNode; readonly lang?: string };

/** Use inside the surface's main landmark. This element owns its vertical scroll. */
export function PageShell({ children, lang, ...header }: PageShellProps) {
  return (
    <div className={styles.pageShellScroll} lang={lang}>
      <div className={styles.pageShellColumn}>
        <PageHeader {...header} wrapIdentity />
        {children}
      </div>
    </div>
  );
}
