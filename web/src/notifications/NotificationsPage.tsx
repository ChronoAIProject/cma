import { useEffect, useEffectEvent, useRef, useState } from 'react';
import type { InboxNotification } from '@cma/client';
import {
  useNotificationReaderActions,
  useNotificationItem,
  useNotificationList,
  type NotificationsClient,
} from '../data/notifications/queries';
import { navigateAppPath } from '../routing/navigationGuard';
import { routePath } from '../routing/routes';
import { Alert } from '../ui/Alert';
import { Badge } from '../ui/Badge';
import { Button, buttonClassName } from '../ui/Button';
import { EmptyState } from '../ui/EmptyState';
import { Link } from '../ui/Link';
import { ListRow } from '../ui/ListRow';
import { PageShell } from '../ui/PageShell';
import { SkeletonRows } from '../ui/Skeleton';
import { notificationCopy } from '../vocabulary/notificationCopy';
import styles from './NotificationsPage.module.css';

function destination(link: InboxNotification['link']) {
  const copy = notificationCopy();
  switch (link?.kind) {
    case 'sandbox':
      return safeResource(link.id)
        ? { href: routePath({ kind: 'sandbox', sandboxId: link.id }), label: copy.openSandbox }
        : undefined;
    case 'agent':
      return safeResource(link.id)
        ? { href: routePath({ kind: 'agent', agentId: link.id }), label: copy.openAgent }
        : undefined;
    case 'platform_settings':
      return {
        href: '/operations?tab=settings&section=feature-switches',
        label: copy.openSettings,
      };
    case 'usage':
      return { href: '/usage', label: copy.openUsage };
    default:
      return undefined;
  }
}

function safeResource(id: string) {
  return /^[a-zA-Z0-9_-]+$/.test(id);
}

function NotificationDetail({
  value,
  present,
}: {
  readonly value: InboxNotification;
  readonly present: (id: string) => Promise<void>;
}) {
  const content = useRef<HTMLDivElement>(null);
  const acknowledge = useEffectEvent(present);
  useEffect(() => {
    if (!content.current || typeof IntersectionObserver !== 'function') return;
    let visible = false;
    let requested = false;
    let active = true;
    const report = () => {
      if (
        !active ||
        !visible ||
        requested ||
        document.visibilityState !== 'visible' ||
        !document.hasFocus()
      )
        return;
      requested = true;
      void acknowledge(value.id).catch(() => {
        requested = false;
      });
    };
    const observer = new IntersectionObserver(([entry]) => {
      visible = entry?.isIntersecting ?? false;
      report();
    });
    observer.observe(content.current);
    document.addEventListener('visibilitychange', report);
    window.addEventListener('focus', report);
    return () => {
      active = false;
      observer.disconnect();
      document.removeEventListener('visibilitychange', report);
      window.removeEventListener('focus', report);
    };
  }, [value.id]);
  const target = destination(value.link);
  return (
    <div ref={content} className={styles.detail}>
      <p>{value.text}</p>
      {target && (
        <Link className={buttonClassName('outline', 'sm')} href={target.href}>
          {target.label}
        </Link>
      )}
    </div>
  );
}

export function NotificationsPage({
  api,
  notificationId,
  active,
}: {
  readonly api: NotificationsClient;
  readonly notificationId?: string;
  readonly active: boolean;
}) {
  const copy = notificationCopy();
  const [cursors, setCursors] = useState<readonly string[]>([]);
  const [readError, setReadError] = useState(false);
  const list = useNotificationList(api, active && notificationId === undefined, cursors.at(-1));
  const item = useNotificationItem(api, active, notificationId);
  const { mark, present } = useNotificationReaderActions(api);
  const selected = notificationId === undefined ? list : item;
  const current = item.isError ? undefined : item.data;
  const page = list.isError ? undefined : list.data;
  const watermark = page?.watermark;
  const markRead = (target: { id: string } | { watermark: string }) => {
    setReadError(false);
    void mark.run(target).catch(() => setReadError(true));
  };
  const next = page?.next;
  return (
    <PageShell
      lang={copy.lang}
      breadcrumbLabel={copy.breadcrumb}
      title={notificationId ? copy.detail : copy.inbox}
      breadcrumb={
        notificationId
          ? [
              {
                label: copy.inbox,
                href: '/notifications',
                onSelect: () => navigateAppPath('/notifications'),
              },
              { label: copy.detail },
            ]
          : undefined
      }
      badge={
        !notificationId && page ? (
          <Badge tone={page.unread_count ? 'active' : 'neutral'}>
            {copy.unreadCount(page.unread_count)}
          </Badge>
        ) : undefined
      }
      actions={
        notificationId
          ? current && (
              <Button
                variant="outline"
                disabled={current.read || mark.isPending}
                onClick={() => markRead({ id: current.id })}
              >
                {copy.read}
              </Button>
            )
          : watermark && (
              <Button
                variant="outline"
                disabled={!page?.unread_count || mark.isPending}
                onClick={() => markRead({ watermark })}
              >
                {copy.readAll}
              </Button>
            )
      }
    >
      {readError && <Alert tone="error">{copy.readError}</Alert>}
      {selected.isError ? (
        <EmptyState
          title={notificationId ? copy.detailUnavailable : copy.inboxUnavailable}
          action={
            <Button variant="outline" onClick={() => void selected.refetch()}>
              {copy.retry}
            </Button>
          }
        />
      ) : selected.isPending && !selected.data ? (
        <SkeletonRows label={copy.loading} rows={notificationId ? 1 : 3} />
      ) : current && notificationId ? (
        <NotificationDetail key={current.id} value={current} present={present.run} />
      ) : (
        <>
          {page?.items.length ? (
            <div className={styles.rows} role="group" aria-label={copy.inboxItems}>
              {page.items.map((entry) => (
                <ListRow
                  key={entry.id}
                  title={entry.text}
                  layout="adaptive"
                  href={routePath({ kind: 'notifications', notificationId: entry.id })}
                  onNavigate={navigateAppPath}
                  trailing={!entry.read && <Badge tone="active">{copy.unread}</Badge>}
                />
              ))}
            </div>
          ) : (
            <EmptyState title={copy.empty} />
          )}
          {(cursors.length > 0 || next) && (
            <nav className={styles.pages} aria-label={copy.pages}>
              {cursors.length > 0 && (
                <Button variant="outline" onClick={() => setCursors(cursors.slice(0, -1))}>
                  {copy.previous}
                </Button>
              )}
              {next && (
                <Button variant="outline" onClick={() => setCursors([...cursors, next])}>
                  {copy.next}
                </Button>
              )}
            </nav>
          )}
        </>
      )}
    </PageShell>
  );
}
