import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import {
  useAuthenticatedSubject,
  useIdentityUncertain,
  useSessionReadSignal,
} from '../auth/context';
import {
  dismissToast,
  invalidateToasts,
  runToastAction,
  useToastEntries,
  useToastAnnouncementRevisions,
  type ToastEntry,
} from '../state/toasts';
import { subscribeToPageFocus } from '../data/pageFocus';
import { AsyncStatus } from './AsyncStatus';
import { Button } from './Button';
import { IconCheckOutline16, IconCloseOutline16, IconWarningOutline16 } from './icons';
import { isFocusAvailable } from './plate';
import styles from './ToastRegion.module.css';

function ToastItem({ entry }: { readonly entry: ToastEntry }) {
  const element = useRef<HTMLLIElement>(null);
  const remaining = useRef(4000);
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const [hidden, setHidden] = useState(document.hidden);

  useEffect(() => {
    const onVisibility = () => setHidden(document.hidden);
    return subscribeToPageFocus(onVisibility);
  }, []);

  useEffect(() => {
    remaining.current = 4000;
  }, [entry.revision]);

  useEffect(() => {
    if (entry.tone !== 'success' || hovered || focused || hidden) return;
    const started = performance.now();
    const timer = setTimeout(() => dismissToast(entry.id, entry.revision), remaining.current);
    return () => {
      remaining.current = Math.max(0, remaining.current - (performance.now() - started));
      clearTimeout(timer);
    };
  }, [entry.id, entry.revision, entry.tone, focused, hidden, hovered]);

  useLayoutEffect(() => {
    const node = element.current;
    return () => {
      if (!node?.contains(document.activeElement)) return;
      const trigger = entry.trigger?.deref();
      queueMicrotask(() => {
        if (
          document.activeElement !== document.body &&
          document.activeElement !== node &&
          document.activeElement?.isConnected
        )
          return;
        if (trigger && isFocusAvailable(trigger)) trigger.focus();
        else
          document
            .querySelector<HTMLElement>('main[tabindex="-1"], main h1[tabindex="-1"]')
            ?.focus();
      });
    };
  }, [entry.trigger]);

  return (
    <li
      ref={element}
      className={styles.toastCard}
      data-tone={entry.tone}
      onPointerEnter={() => setHovered(true)}
      onPointerLeave={() => setHovered(false)}
      onFocus={() => setFocused(true)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false);
      }}
    >
      <span className={styles.toastIcon} aria-hidden="true">
        {entry.tone === 'success' ? (
          <IconCheckOutline16 />
        ) : entry.tone === 'info' ? (
          <span>i</span>
        ) : (
          <IconWarningOutline16 />
        )}
      </span>
      <span className={styles.toastMessage}>{entry.message}</span>
      {entry.action ? (
        <Button
          size="sm"
          variant="primary"
          data-toast-action={entry.id}
          onClick={() => runToastAction(entry.id, entry.revision)}
        >
          {entry.action.label}
        </Button>
      ) : null}
      <Button
        size="sm"
        variant="toolbar"
        placement={styles.toastDismiss}
        icon={<IconCloseOutline16 />}
        aria-label="Dismiss notification"
        onClick={() => dismissToast(entry.id, entry.revision)}
      />
    </li>
  );
}

export function ToastRegion() {
  const entries = useToastEntries();
  const revisions = useToastAnnouncementRevisions();
  const viewer = useAuthenticatedSubject();
  const uncertain = useIdentityUncertain();
  const lifetime = useSessionReadSignal();
  const previousViewer = useRef(viewer);
  useLayoutEffect(() => {
    if (previousViewer.current !== viewer) {
      invalidateToasts({ viewerId: previousViewer.current ?? null });
      previousViewer.current = viewer;
    }
    if (uncertain || lifetime?.aborted) invalidateToasts({});
    const abort = () => invalidateToasts({});
    lifetime?.addEventListener('abort', abort, { once: true });
    return () => lifetime?.removeEventListener('abort', abort);
  }, [viewer, uncertain, lifetime]);
  const visible = entries.filter(
    ({ scope }) =>
      !uncertain && !lifetime?.aborted && (viewer === undefined || scope.viewerId === viewer),
  );
  const polite = visible.find(
    (entry) => entry.revision === revisions.polite && entry.tone !== 'error',
  );
  const assertive = visible.find(
    (entry) => entry.revision === revisions.assertive && entry.tone === 'error',
  );
  const stack = useRef<HTMLUListElement>(null);
  useLayoutEffect(() => {
    const list = stack.current;
    if (!list) return;
    const items = Array.from(list.children) as HTMLLIElement[];
    const place = () => {
      const content =
        items.reduce((height, item) => height + item.offsetHeight, 0) +
        Math.max(0, items.length - 1) * 8;
      const offset = Math.max(0, list.clientHeight - 4 - content);
      // Transform the stack's visible content so expiry does not shift the page's layout boxes.
      for (const item of items) item.style.transform = `translateY(${offset}px)`;
    };
    place();
    list.scrollTop = list.scrollHeight;
    if (typeof ResizeObserver === 'undefined') return;
    const resize = new ResizeObserver(place);
    resize.observe(list);
    for (const item of items) resize.observe(item);
    return () => resize.disconnect();
  });
  return (
    <section className={styles.toastRegion} aria-label="Notifications">
      <AsyncStatus live="polite" aria-atomic="true" className="sr-only">
        {polite ? <span key={polite.revision}>{polite.message}</span> : null}
      </AsyncStatus>
      <AsyncStatus live="assertive" aria-atomic="true" className="sr-only">
        {assertive ? <span key={assertive.revision}>{assertive.message}</span> : null}
      </AsyncStatus>
      <ul
        ref={stack}
        className={styles.toastStack}
        aria-label="Current notifications"
        hidden={visible.length === 0}
      >
        {visible.map((entry) => (
          <ToastItem key={entry.id} entry={entry} />
        ))}
      </ul>
    </section>
  );
}
