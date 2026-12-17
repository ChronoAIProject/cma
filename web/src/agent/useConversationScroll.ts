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
    let historyIncomplete = false;
    let readerScroll: { top: number; direction: number; expires: number } | undefined;
    let scrollbarDrag: { pointerId: number; top: number } | undefined;
    let removeRestoreInputs: (() => void) | undefined;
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
      removeRestoreInputs?.();
      removeRestoreInputs = undefined;
    };

    if (restore) {
      const passive = { passive: true };
      const capture = { passive: true, capture: true };
      let pendingTab: { event: KeyboardEvent; expires: number } | undefined;
      let touchY: number | undefined;

      const noteTab = (event: KeyboardEvent) => {
        pendingTab = undefined;
        if (
          event.isTrusted &&
          event.key === 'Tab' &&
          !event.altKey &&
          !event.ctrlKey &&
          !event.metaKey
        )
          pendingTab = {
            event,
            expires: performance.now() + scrollInputWindow,
          };
      };
      const acceptTabFocus = (event: FocusEvent) => {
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
        finishRestore();
        track();
      };
      const onWheel = (event: WheelEvent) => {
        if (!event.ctrlKey && event.deltaY !== 0) noteReaderScroll(event, Math.sign(event.deltaY));
      };
      const onTouchStart = (event: TouchEvent) => {
        touchY = event.touches.length === 1 ? event.touches[0]?.clientY : undefined;
      };
      const onTouchMove = (event: TouchEvent) => {
        const y = event.touches.length === 1 ? event.touches[0]?.clientY : undefined;
        if (touchY !== undefined && y !== undefined && touchY !== y)
          noteReaderScroll(event, Math.sign(touchY - y));
        touchY = y;
      };
      const onScrollKey = (event: KeyboardEvent) => {
        if (event.altKey || event.ctrlKey || event.metaKey) return;
        const target = event.target;
        if (target instanceof HTMLElement) {
          if (target.isContentEditable || target.closest('input, textarea, select')) return;
          if (event.key === ' ' && target.closest('button, [role="button"]')) return;
        }
        if (upKeys.has(event.key)) noteReaderScroll(event, -1);
        else if (downKeys.has(event.key)) noteReaderScroll(event, 1);
        else if (event.key === ' ') noteReaderScroll(event, event.shiftKey ? -1 : 1);
      };
      const onPointerDown = (event: PointerEvent) => {
        if (event.button !== 0 || event.pointerType === 'touch' || event.target !== scroller)
          return;
        const bounds = scroller.getBoundingClientRect();
        const contentLeft = bounds.left + scroller.clientLeft;
        if (
          event.isTrusted &&
          (event.clientX < contentLeft || event.clientX >= contentLeft + scroller.clientWidth)
        )
          scrollbarDrag = { pointerId: event.pointerId, top: readerTop() };
      };
      const endScrollbarDrag = (event: PointerEvent) => {
        if (event.pointerId === scrollbarDrag?.pointerId) {
          track();
          scrollbarDrag = undefined;
        }
      };
      const clearScrollbarDrag = () => {
        scrollbarDrag = undefined;
      };
      const onPointerMove = (event: PointerEvent) => {
        if (event.pointerType !== 'touch' && event.buttons & 1 && event.movementY !== 0)
          noteReaderScroll(event, 0);
      };

      window.addEventListener('keydown', noteTab, capture);
      window.addEventListener('focusin', acceptTabFocus, capture);
      scroller.addEventListener('wheel', onWheel);
      scroller.addEventListener('touchstart', onTouchStart, passive);
      scroller.addEventListener('touchmove', onTouchMove);
      scroller.addEventListener('keydown', onScrollKey, passive);
      scroller.addEventListener('pointerdown', onPointerDown, passive);
      window.addEventListener('pointerup', endScrollbarDrag, passive);
      window.addEventListener('pointercancel', endScrollbarDrag, passive);
      window.addEventListener('blur', clearScrollbarDrag, passive);
      scroller.addEventListener('pointermove', onPointerMove, passive);
      removeRestoreInputs = () => {
        window.removeEventListener('keydown', noteTab, capture);
        window.removeEventListener('focusin', acceptTabFocus, capture);
        scroller.removeEventListener('wheel', onWheel);
        scroller.removeEventListener('touchstart', onTouchStart);
        scroller.removeEventListener('touchmove', onTouchMove);
        scroller.removeEventListener('keydown', onScrollKey);
        scroller.removeEventListener('pointerdown', onPointerDown);
        window.removeEventListener('pointerup', endScrollbarDrag);
        window.removeEventListener('pointercancel', endScrollbarDrag);
        window.removeEventListener('blur', clearScrollbarDrag);
        scroller.removeEventListener('pointermove', onPointerMove);
      };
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

    const follow = (settledHistory = false) => {
      if (!pinned) return;
      const top = scroller.scrollTop;
      if (!settledHistory && top < previousTop && !isNearEnd(top)) {
        track();
        return;
      }
      scroller.scrollTop = scroller.scrollHeight;
      previousTop = scroller.scrollTop;
    };

    syncLayout.current = (loading) => {
      const settledHistory = historyIncomplete && !loading;
      historyIncomplete = loading;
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
      // Native anchoring may move the scroll offset as history feedback disappears.
      follow(settledHistory);
    };
    scroller.addEventListener('scroll', track, { passive: true });
    window.addEventListener('pagehide', track);
    const observer =
      typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(() => follow());
    observer?.observe(scroller);
    for (const child of scroller.children) observer?.observe(child);
    return () => {
      track();
      finishRestore();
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
