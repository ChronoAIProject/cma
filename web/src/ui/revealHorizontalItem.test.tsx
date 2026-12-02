import { act, render } from '@testing-library/react';
import { useRef } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { revealHorizontalItem, useRevealHorizontalItem } from './revealHorizontalItem';

function rect(left: number, width: number): DOMRect {
  return {
    x: left,
    y: 0,
    left,
    top: 0,
    right: left + width,
    bottom: 40,
    width,
    height: 40,
    toJSON: () => ({}),
  } as DOMRect;
}

function makeContainer({
  left = 0,
  clientWidth,
  scrollWidth,
  scrollLeft = 0,
  clientLeft = 0,
  paddingLeft = 0,
  paddingRight = 0,
}: {
  readonly left?: number;
  readonly clientWidth: number;
  readonly scrollWidth: number;
  readonly scrollLeft?: number;
  readonly clientLeft?: number;
  readonly paddingLeft?: number;
  readonly paddingRight?: number;
}) {
  const container = document.createElement('div');
  if (paddingLeft > 0) container.style.paddingLeft = `${paddingLeft}px`;
  if (paddingRight > 0) container.style.paddingRight = `${paddingRight}px`;
  Object.defineProperties(container, {
    clientWidth: { configurable: true, value: clientWidth },
    scrollWidth: { configurable: true, value: scrollWidth },
    clientLeft: { configurable: true, value: clientLeft },
  });
  container.scrollLeft = scrollLeft;
  container.scrollTop = 24;
  container.getBoundingClientRect = () => rect(left, clientWidth + clientLeft);
  return container;
}

function makeItem(
  container: HTMLElement,
  {
    contentLeft,
    width,
    containerLeft = 0,
    marginLeft = 0,
    marginRight = 0,
  }: {
    readonly contentLeft: number;
    readonly width: number;
    readonly containerLeft?: number;
    readonly marginLeft?: number;
    readonly marginRight?: number;
  },
) {
  const item = document.createElement('button');
  if (marginLeft > 0) item.style.marginLeft = `${marginLeft}px`;
  if (marginRight > 0) item.style.marginRight = `${marginRight}px`;
  item.getBoundingClientRect = () =>
    rect(containerLeft + contentLeft - container.scrollLeft, width);
  container.appendChild(item);
  return item;
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('revealHorizontalItem', () => {
  it('leaves scrollLeft unchanged when the active item is already fully visible', () => {
    const container = makeContainer({ clientWidth: 300, scrollWidth: 500, scrollLeft: 40 });
    const item = makeItem(container, { contentLeft: 80, width: 90 });

    revealHorizontalItem(container, item);

    expect(container.scrollLeft).toBe(40);
    expect(container.scrollTop).toBe(24);
  });

  it('scrolls right minimally to reveal an item clipped past the right edge, including fractional rects', () => {
    // Matches the 375px Sandbox tablist geometry from #4651.
    const container = makeContainer({
      left: 16,
      clientWidth: 333,
      scrollWidth: 372,
      scrollLeft: 0,
    });
    const item = makeItem(container, {
      containerLeft: 16,
      contentLeft: 287.09375,
      width: 84.84375,
    });
    const scrollIntoView = vi.fn();
    item.scrollIntoView = scrollIntoView;

    revealHorizontalItem(container, item);

    expect(container.scrollLeft).toBe(39);
    expect(item.getBoundingClientRect().right).toBeLessThanOrEqual(
      container.getBoundingClientRect().right,
    );
    expect(container.scrollTop).toBe(24);
    expect(scrollIntoView).not.toHaveBeenCalled();

    // Idempotent once visible.
    revealHorizontalItem(container, item);
    expect(container.scrollLeft).toBe(39);
  });

  it('scrolls left minimally to reveal an item clipped past the left edge', () => {
    const container = makeContainer({ clientWidth: 300, scrollWidth: 600, scrollLeft: 150 });
    const item = makeItem(container, { contentLeft: 110, width: 80 });

    revealHorizontalItem(container, item);

    expect(container.scrollLeft).toBe(110);
    expect(item.getBoundingClientRect().left).toBe(0);
    expect(container.scrollTop).toBe(24);
  });

  it('leaves scrollLeft unchanged when the container does not overflow horizontally', () => {
    const container = makeContainer({ clientWidth: 400, scrollWidth: 400, scrollLeft: 0 });
    const item = makeItem(container, { contentLeft: 360, width: 80 });

    revealHorizontalItem(container, item);

    expect(container.scrollLeft).toBe(0);
  });

  it('reserves a minimum margin for a focused item on either edge when it fits', () => {
    const container = makeContainer({ clientWidth: 300, scrollWidth: 600 });
    const item = makeItem(container, { contentLeft: 240, width: 80 });

    revealHorizontalItem(container, item, 4);
    expect(container.scrollLeft).toBe(24);
    expect(item.getBoundingClientRect().right).toBe(296);

    container.scrollLeft = 245;
    revealHorizontalItem(container, item, 4);
    expect(container.scrollLeft).toBe(236);
    expect(item.getBoundingClientRect().left).toBe(4);
  });

  it('clamps scrollLeft to [0, scrollWidth - clientWidth]', () => {
    const rightContainer = makeContainer({ clientWidth: 300, scrollWidth: 500, scrollLeft: 120 });
    const rightItem = makeItem(rightContainer, { contentLeft: 460, width: 100 });
    revealHorizontalItem(rightContainer, rightItem);
    expect(rightContainer.scrollLeft).toBe(200);

    const leftContainer = makeContainer({ clientWidth: 300, scrollWidth: 500, scrollLeft: 40 });
    const leftItem = makeItem(leftContainer, { contentLeft: -30, width: 80 });
    revealHorizontalItem(leftContainer, leftItem);
    expect(leftContainer.scrollLeft).toBe(0);
  });

  it('respects container horizontal padding and item horizontal margins', () => {
    const container = makeContainer({
      clientWidth: 375,
      scrollWidth: 540,
      scrollLeft: 0,
      paddingLeft: 16,
      paddingRight: 16,
    });
    const item = makeItem(container, {
      contentLeft: 400,
      width: 110,
      marginLeft: 4,
      marginRight: 4,
    });

    revealHorizontalItem(container, item);

    // Safe right edge is 375 - 16 = 359; item right + 4px margin is 514 => delta 155.
    expect(container.scrollLeft).toBe(155);

    const leftItem = makeItem(container, {
      contentLeft: 20,
      width: 90,
      marginLeft: 4,
      marginRight: 4,
    });
    revealHorizontalItem(container, leftItem);
    // Safe left edge is 16; item left - 4px margin is 16 => scrollLeft 0.
    expect(container.scrollLeft).toBe(0);
  });

  it('aligns the start edge when a single item is wider than the container', () => {
    const container = makeContainer({ clientWidth: 200, scrollWidth: 600, scrollLeft: 0 });
    const wideItem = makeItem(container, { contentLeft: 240, width: 260 });

    revealHorizontalItem(container, wideItem);

    expect(container.scrollLeft).toBe(240);
  });
});

describe('useRevealHorizontalItem', () => {
  function Strip({
    active,
    enabled = true,
    items,
    clientWidth,
  }: {
    readonly active: string;
    readonly enabled?: boolean;
    readonly items: readonly {
      readonly id: string;
      readonly start: number;
      readonly width: number;
    }[];
    readonly clientWidth: number;
  }) {
    const containerRef = useRef<HTMLDivElement>(null);
    const itemsRef = useRef(new Map<string, HTMLElement>());
    const scrollWidth = items.reduce((max, item) => Math.max(max, item.start + item.width), 0);

    useRevealHorizontalItem({
      containerRef,
      itemsRef,
      activeKey: active,
      enabled,
      layoutKey: items.map((item) => item.id).join(','),
    });

    return (
      <div
        data-testid="strip"
        ref={(node) => {
          containerRef.current = node;
          if (!node) return;
          Object.defineProperties(node, {
            clientWidth: { configurable: true, value: clientWidth },
            scrollWidth: { configurable: true, value: Math.max(clientWidth, scrollWidth) },
          });
          node.getBoundingClientRect = () => rect(0, clientWidth);
        }}
      >
        {items.map((item) => (
          <button
            key={item.id}
            type="button"
            ref={(node) => {
              if (!node) {
                itemsRef.current.delete(item.id);
                return;
              }
              node.getBoundingClientRect = () =>
                rect(item.start - (containerRef.current?.scrollLeft ?? 0), item.width);
              itemsRef.current.set(item.id, node);
            }}
          >
            {item.id}
          </button>
        ))}
      </div>
    );
  }

  it('reveals on initial mount, selection changes, resize narrowing, and leaves manual scroll intact on unrelated renders', () => {
    const observers: ResizeObserverCallback[] = [];
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(callback: ResizeObserverCallback) {
          observers.push(callback);
        }
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );

    const items = [
      { id: 'overview', start: 0, width: 120 },
      { id: 'workspaces', start: 120, width: 130 },
      { id: 'activity', start: 250, width: 140 },
    ];

    const { getByTestId, rerender } = render(
      <Strip active="activity" items={items} clientWidth={420} />,
    );
    const strip = getByTestId('strip');
    // Fits on desktop without scrolling.
    expect(strip.scrollLeft).toBe(0);

    // Narrow to mobile width and notify ResizeObserver.
    Object.defineProperty(strip, 'clientWidth', { configurable: true, value: 300 });
    strip.getBoundingClientRect = () => rect(0, 300);
    act(() => {
      for (const callback of observers) callback([], {} as ResizeObserver);
    });
    expect(strip.scrollLeft).toBe(90);

    // Unrelated re-render does not snap back a user's manual horizontal scroll.
    strip.scrollLeft = 20;
    rerender(<Strip active="activity" items={items} clientWidth={300} />);
    expect(strip.scrollLeft).toBe(20);

    // Selection change reveals the newly selected left-edge tab.
    rerender(<Strip active="overview" items={items} clientWidth={300} />);
    expect(strip.scrollLeft).toBe(0);
  });

  it('reveals when enabled switches true and when new items push the active item off-screen', () => {
    const initial = [
      { id: 'overview', start: 0, width: 100 },
      { id: 'activity', start: 100, width: 100 },
    ];
    const expanded = [
      { id: 'overview', start: 0, width: 100 },
      { id: 'connection', start: 100, width: 140 },
      { id: 'routing', start: 240, width: 140 },
      { id: 'activity', start: 380, width: 100 },
    ];

    const { getByTestId, rerender } = render(
      <Strip active="activity" enabled={false} items={expanded} clientWidth={300} />,
    );
    const strip = getByTestId('strip');
    expect(strip.scrollLeft).toBe(0);

    // Opening reveals the active item.
    rerender(<Strip active="activity" enabled items={initial} clientWidth={300} />);
    expect(strip.scrollLeft).toBe(0);

    // Inserting earlier items shifts the active item past the right edge.
    rerender(<Strip active="activity" enabled items={expanded} clientWidth={300} />);
    expect(strip.scrollLeft).toBe(180);
  });

  it('falls back to window resize events when ResizeObserver is unavailable', () => {
    vi.stubGlobal('ResizeObserver', undefined);
    const items = [
      { id: 'overview', start: 0, width: 120 },
      { id: 'activity', start: 260, width: 140 },
    ];
    const { getByTestId } = render(<Strip active="activity" items={items} clientWidth={420} />);
    const strip = getByTestId('strip');
    expect(strip.scrollLeft).toBe(0);

    Object.defineProperty(strip, 'clientWidth', { configurable: true, value: 300 });
    strip.getBoundingClientRect = () => rect(0, 300);
    act(() => {
      window.dispatchEvent(new Event('resize'));
    });
    expect(strip.scrollLeft).toBe(100);
  });
});
