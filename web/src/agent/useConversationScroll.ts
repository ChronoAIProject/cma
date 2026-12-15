import { useLayoutEffect, useRef } from 'react';
import type { AgentViewPosition } from './viewPosition';

const durableMessages = '[data-message-key^="message:event:"]';
const bottomThreshold = 48;

function readingAnchor(scroller: HTMLElement) {
  const viewport = scroller.getBoundingClientRect();
  for (const row of scroller.querySelectorAll<HTMLElement>(durableMessages)) {
    const bounds = row.getBoundingClientRect();
    if (bounds.top >= viewport.bottom) break;
    if (bounds.bottom > viewport.top)
      return { key: row.dataset.messageKey!, offset: bounds.top - viewport.top };
  }
}

export function useConversationScroll(
  position: AgentViewPosition | undefined,
  historyLoading: boolean,
) {
  const endRef = useRef<HTMLDivElement>(null);
  const syncLayout = useRef<((loading: boolean) => void) | undefined>(undefined);

  useLayoutEffect(() => {
    const scroller = endRef.current?.closest('.agent-surface__conversation');
    if (!(scroller instanceof HTMLElement)) return;
    let pinned = position?.pinned ?? true;
    let restore = !pinned && position !== undefined;
    let previousTop = scroller.scrollTop;

    const isNearEnd = (top: number) =>
      scroller.scrollHeight - top - scroller.clientHeight <= bottomThreshold;

    const track = () => {
      if (scroller.clientHeight === 0) return;
      const top = scroller.scrollTop;
      const moved = top !== previousTop;
      if (restore && !moved) return;
      restore = false;
      if (isNearEnd(top)) pinned = true;
      else if (top < previousTop) pinned = false;
      previousTop = top;
      if (position === undefined || (!moved && position.pinned === pinned)) return;
      position.top = top;
      position.pinned = pinned;
      position.anchor = pinned ? undefined : readingAnchor(scroller);
      position.persist?.();
    };

    const follow = () => {
      if (!pinned) return;
      const top = scroller.scrollTop;
      if (top < previousTop && !isNearEnd(top)) {
        track();
        return;
      }
      scroller.scrollTop = scroller.scrollHeight;
      previousTop = scroller.scrollTop;
    };

    syncLayout.current = (loading) => {
      if (restore) track();
      if (restore && position !== undefined && !loading) {
        const anchor = position.anchor;
        const row =
          anchor &&
          scroller.querySelector<HTMLElement>(`[data-message-key="${CSS.escape(anchor.key)}"]`);
        const top = row
          ? scroller.scrollTop +
            row.getBoundingClientRect().top -
            scroller.getBoundingClientRect().top -
            anchor.offset
          : position.top;
        scroller.scrollTop = Math.max(0, top);
        previousTop = scroller.scrollTop;
        restore = false;
      }
      follow();
    };
    scroller.addEventListener('scroll', track, { passive: true });
    window.addEventListener('pagehide', track);
    const observer = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(follow);
    observer?.observe(scroller);
    for (const child of scroller.children) observer?.observe(child);
    return () => {
      track();
      scroller.removeEventListener('scroll', track);
      window.removeEventListener('pagehide', track);
      observer?.disconnect();
      syncLayout.current = undefined;
    };
  }, [position]);

  // Keep following growth on each content commit as well as layout-only resizes.
  useLayoutEffect(() => {
    syncLayout.current?.(historyLoading);
  });

  return endRef;
}
