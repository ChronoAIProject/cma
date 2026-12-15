import { useLayoutEffect, useRef } from 'react';
import type { AgentViewPosition } from './viewPosition';

const durableMessages = '[data-message-key^="message:event:"]';
const bottomThreshold = 48;
const scrollInputWindow = 200;
const upKeys = new Set(['ArrowUp', 'PageUp', 'Home']);
const downKeys = new Set(['ArrowDown', 'PageDown', 'End']);
const scrollCorrections = new WeakMap<HTMLElement, number>();

export function compensateConversationScroll(scroller: HTMLElement, offset: number) {
  const previousTop = scroller.scrollTop;
  scroller.scrollTop += offset;
  const applied = scroller.scrollTop - previousTop;
  scrollCorrections.set(scroller, (scrollCorrections.get(scroller) ?? 0) + applied);
}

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
    let readerScroll: { top: number; direction: number; expires: number } | undefined;
    let scrollbarDrag: { pointerId: number; top: number } | undefined;
    const restoreInputs = new AbortController();
    const readerTop = () => scroller.scrollTop - (scrollCorrections.get(scroller) ?? 0);

    const isNearEnd = (top: number) =>
      scroller.scrollHeight - top - scroller.clientHeight <= bottomThreshold;

    const noteReaderScroll = (event: Event, direction: number) => {
      if (!event.isTrusted || event.defaultPrevented) return;
      const top = scroller.scrollTop;
      const distanceFromEnd = scroller.scrollHeight - scroller.clientHeight - top;
      if (
        (direction < 0 && top <= 0) ||
        (direction > 0 && distanceFromEnd <= 0) ||
        (top <= 0 && distanceFromEnd <= 0)
      )
        return;
      readerScroll = {
        top: readerTop(),
        direction,
        expires: performance.now() + scrollInputWindow,
      };
    };

    const finishRestore = () => {
      restore = false;
      restoreInputs.abort();
    };

    if (restore) {
      const inputOptions = { passive: true, signal: restoreInputs.signal };
      const focusOptions = { ...inputOptions, capture: true };
      let pendingTab: { event: KeyboardEvent; top: number; expires: number } | undefined;
      window.addEventListener(
        'keydown',
        (event) => {
          pendingTab = undefined;
          if (
            event.isTrusted &&
            event.key === 'Tab' &&
            !event.altKey &&
            !event.ctrlKey &&
            !event.metaKey &&
            event.target instanceof Node &&
            !scroller.contains(event.target)
          )
            pendingTab = {
              event,
              top: readerTop(),
              expires: performance.now() + scrollInputWindow,
            };
        },
        focusOptions,
      );
      window.addEventListener(
        'focusin',
        (event) => {
          const tab = pendingTab;
          pendingTab = undefined;
          if (
            !tab ||
            tab.event.defaultPrevented ||
            performance.now() > tab.expires ||
            !event.isTrusted ||
            !(event.target instanceof Node) ||
            !scroller.contains(event.target)
          )
            return;
          readerScroll = { top: tab.top, direction: 0, expires: tab.expires };
          track();
        },
        focusOptions,
      );
      let touchY: number | undefined;
      scroller.addEventListener(
        'wheel',
        (event) => {
          if (!event.ctrlKey && event.deltaY !== 0)
            noteReaderScroll(event, Math.sign(event.deltaY));
        },
        { signal: restoreInputs.signal },
      );
      scroller.addEventListener(
        'touchstart',
        (event) => {
          touchY = event.touches.length === 1 ? event.touches[0]?.clientY : undefined;
        },
        inputOptions,
      );
      scroller.addEventListener(
        'touchmove',
        (event) => {
          const y = event.touches.length === 1 ? event.touches[0]?.clientY : undefined;
          if (touchY !== undefined && y !== undefined && touchY !== y)
            noteReaderScroll(event, Math.sign(touchY - y));
          touchY = y;
        },
        { signal: restoreInputs.signal },
      );
      scroller.addEventListener(
        'keydown',
        (event) => {
          if (event.altKey || event.ctrlKey || event.metaKey) return;
          const target = event.target;
          if (target instanceof HTMLElement) {
            if (target.isContentEditable || target.closest('input, textarea, select')) return;
            if (event.key === ' ' && target.closest('button, [role="button"]')) return;
          }
          if (upKeys.has(event.key)) noteReaderScroll(event, -1);
          else if (downKeys.has(event.key)) noteReaderScroll(event, 1);
          else if (event.key === ' ') noteReaderScroll(event, event.shiftKey ? -1 : 1);
        },
        inputOptions,
      );
      scroller.addEventListener(
        'pointerdown',
        (event) => {
          if (event.button !== 0 || event.pointerType === 'touch' || event.target !== scroller)
            return;
          const bounds = scroller.getBoundingClientRect();
          const contentLeft = bounds.left + scroller.clientLeft;
          if (
            event.isTrusted &&
            (event.clientX < contentLeft || event.clientX >= contentLeft + scroller.clientWidth)
          )
            scrollbarDrag = { pointerId: event.pointerId, top: readerTop() };
        },
        inputOptions,
      );
      const endScrollbarDrag = (event: PointerEvent) => {
        if (event.pointerId === scrollbarDrag?.pointerId) {
          track();
          scrollbarDrag = undefined;
        }
      };
      window.addEventListener('pointerup', endScrollbarDrag, inputOptions);
      window.addEventListener('pointercancel', endScrollbarDrag, inputOptions);
      window.addEventListener(
        'blur',
        () => {
          scrollbarDrag = undefined;
        },
        inputOptions,
      );
      scroller.addEventListener(
        'pointermove',
        (event) => {
          if (event.pointerType !== 'touch' && event.buttons & 1 && event.movementY !== 0)
            noteReaderScroll(event, 0);
        },
        inputOptions,
      );
    }

    const track = () => {
      if (scroller.clientHeight === 0) return;
      const top = scroller.scrollTop;
      const moved = top !== previousTop;
      if (restore) {
        const currentTop = readerTop();
        const dragged = scrollbarDrag !== undefined && currentTop !== scrollbarDrag.top;
        const inputDirection = readerScroll ? Math.sign(currentTop - readerScroll.top) : 0;
        const scrolled =
          readerScroll !== undefined &&
          readerScroll.expires >= performance.now() &&
          inputDirection !== 0 &&
          (readerScroll.direction === 0 || inputDirection === readerScroll.direction);
        if (!dragged && !scrolled) return;
        finishRestore();
      }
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
        finishRestore();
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
      restoreInputs.abort();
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
