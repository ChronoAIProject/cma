import { useLayoutEffect, type RefObject } from 'react';

const SUBPIXEL_EPSILON = 0.01;

function parsePixels(value: string): number {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
}

function horizontalEdges(
  element: HTMLElement,
  leftProp: 'paddingLeft' | 'marginLeft',
  rightProp: 'paddingRight' | 'marginRight',
): readonly [number, number] {
  if (typeof window === 'undefined' || typeof window.getComputedStyle !== 'function') {
    return [0, 0];
  }
  const style = window.getComputedStyle(element);
  return [parsePixels(style[leftProp]), parsePixels(style[rightProp])];
}

/**
 * Scroll a horizontally overflowing strip just enough to bring `item` fully
 * into view without causing vertical page or dialog scrolling. A minimum
 * item margin can reserve room for a focus indicator when space permits.
 */
export function revealHorizontalItem(
  container: HTMLElement | null | undefined,
  item: HTMLElement | null | undefined,
  minimumItemMargin = 0,
): void {
  if (!container || !item) return;

  const clientWidth = container.clientWidth;
  const maxScroll = container.scrollWidth - clientWidth;
  if (clientWidth <= 0 || maxScroll <= 0) return;

  const containerRect = container.getBoundingClientRect();
  const itemRect = item.getBoundingClientRect();
  if (containerRect.width <= 0 || itemRect.width <= 0) return;

  const visibleLeft = containerRect.left + container.clientLeft;
  const visibleRight = Math.min(visibleLeft + clientWidth, containerRect.right);
  const visibleWidth = visibleRight - visibleLeft;
  if (visibleWidth <= 0) return;

  const [rawPadLeft, rawPadRight] = horizontalEdges(container, 'paddingLeft', 'paddingRight');
  const [marginLeft, marginRight] = horizontalEdges(item, 'marginLeft', 'marginRight');
  const rawMarginLeft = Math.max(minimumItemMargin, marginLeft);
  const rawMarginRight = Math.max(minimumItemMargin, marginRight);
  const marginWidth = itemRect.width + rawMarginLeft + rawMarginRight;
  const useMargins = marginWidth <= visibleWidth;
  const usePadding = marginWidth + rawPadLeft + rawPadRight <= visibleWidth;

  const itemLeft = itemRect.left - (useMargins ? rawMarginLeft : 0);
  const itemRight = itemRect.right + (useMargins ? rawMarginRight : 0);
  const safeLeft = visibleLeft + (usePadding ? rawPadLeft : 0);
  const safeRight = visibleRight - (usePadding ? rawPadRight : 0);

  let delta = 0;
  if (itemRect.width > visibleWidth) {
    delta = itemRect.left - visibleLeft;
  } else if (itemLeft < safeLeft) {
    delta = itemLeft - safeLeft;
  } else if (itemRight > safeRight) {
    delta = itemRight - safeRight;
  }

  if (Math.abs(delta) <= SUBPIXEL_EPSILON) return;

  const rawTarget = container.scrollLeft + delta;
  const rounded = delta > 0 ? Math.ceil(rawTarget) : Math.floor(rawTarget);
  const nextScrollLeft = Math.max(0, Math.min(maxScroll, rounded));
  if (nextScrollLeft !== container.scrollLeft) {
    container.scrollLeft = nextScrollLeft;
  }
}

/** Reveal on mount and when the horizontal layout changes. */
export function observeHorizontalItem(
  container: HTMLElement,
  getItem: () => HTMLElement | undefined,
): (() => void) | undefined {
  const item = getItem();
  if (!item) return;
  const reveal = () => revealHorizontalItem(container, getItem());
  reveal();

  let lastClientWidth = container.clientWidth;
  let lastScrollWidth = container.scrollWidth;
  let lastItemWidth = item.getBoundingClientRect().width;

  const onResize = () => {
    const currentItem = getItem();
    const nextClientWidth = container.clientWidth;
    const nextScrollWidth = container.scrollWidth;
    const nextItemWidth = currentItem?.getBoundingClientRect().width ?? 0;
    if (
      nextClientWidth === lastClientWidth &&
      nextScrollWidth === lastScrollWidth &&
      nextItemWidth === lastItemWidth
    ) {
      return;
    }
    lastClientWidth = nextClientWidth;
    lastScrollWidth = nextScrollWidth;
    lastItemWidth = nextItemWidth;
    reveal();
  };

  if (typeof ResizeObserver !== 'undefined') {
    const observer = new ResizeObserver(onResize);
    // A layout commit can run inside another observer's delivery. Register the
    // strip in the next frame so its first notification can run at its own depth.
    const frame = requestAnimationFrame(() => {
      observer.observe(container);
      observer.observe(item);
    });
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }

  window.addEventListener('resize', onResize);
  return () => window.removeEventListener('resize', onResize);
}

export interface UseRevealHorizontalItemOptions<K extends string> {
  readonly containerRef: RefObject<HTMLElement | null>;
  readonly itemsRef: RefObject<ReadonlyMap<K, HTMLElement>>;
  readonly activeKey: K | undefined;
  readonly enabled?: boolean;
  /** Changes when the strip's item set or order changes and shifts layout. */
  readonly layoutKey?: string;
}

/**
 * Keep the active item in a horizontally scrollable strip visible on mount,
 * deep-link, selection change, item-list layout change, and container resize.
 */
export function useRevealHorizontalItem<K extends string>({
  containerRef,
  itemsRef,
  activeKey,
  enabled = true,
  layoutKey = '',
}: UseRevealHorizontalItemOptions<K>): void {
  useLayoutEffect(() => {
    if (!enabled || activeKey === undefined) return;
    const container = containerRef.current;
    if (container) return observeHorizontalItem(container, () => itemsRef.current.get(activeKey));
  }, [containerRef, itemsRef, activeKey, enabled, layoutKey]);
}
