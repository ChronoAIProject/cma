function makeRect(left: number, width: number, height = 44): DOMRect {
  return {
    x: left,
    y: 0,
    left,
    top: 0,
    right: left + width,
    bottom: height,
    width,
    height,
    toJSON: () => ({}),
  } as DOMRect;
}

export interface HorizontalStripLayoutOptions {
  readonly containerSelector: string;
  readonly left?: number;
  readonly clientWidth: number;
  readonly paddingLeft?: number;
  readonly paddingRight?: number;
  readonly gap?: number;
  readonly defaultItemWidth?: number;
  readonly itemWidths?: Readonly<Record<string, number>>;
}

export interface HorizontalStripLayoutHandle {
  setClientWidth(nextWidth: number): void;
  restore(): void;
}

/**
 * Simulate horizontally overflowing strip geometry in jsdom so initial-mount
 * `useLayoutEffect`, dynamic item insertion, hidden modals, and resize tests
 * observe realistic `clientWidth`, `scrollWidth`, and `getBoundingClientRect`
 * values that shift live with `container.scrollLeft`.
 */
export function stubHorizontalStripLayout(
  options: HorizontalStripLayoutOptions,
): HorizontalStripLayoutHandle {
  const left = options.left ?? 0;
  let currentClientWidth = options.clientWidth;
  const paddingLeft = options.paddingLeft ?? 0;
  const paddingRight = options.paddingRight ?? 0;
  const gap = options.gap ?? 0;
  const defaultItemWidth = options.defaultItemWidth ?? 100;
  const itemWidths = options.itemWidths ?? {};

  const originalClientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'clientWidth');
  const originalScrollWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollWidth');
  const originalRect = HTMLElement.prototype.getBoundingClientRect;
  const originalComputedStyle = window.getComputedStyle;

  const isVisibleContainer = (element: HTMLElement) =>
    element.matches(options.containerSelector) && element.closest('[hidden]') === null;

  const isHiddenContainer = (element: HTMLElement) =>
    element.matches(options.containerSelector) && element.closest('[hidden]') !== null;

  const widthOf = (button: HTMLElement) =>
    itemWidths[button.textContent?.trim() ?? ''] ?? defaultItemWidth;

  const measureButtons = (container: HTMLElement) => {
    const buttons = Array.from(container.children).filter(
      (child): child is HTMLButtonElement => child instanceof HTMLButtonElement,
    );
    const positions = new Map<
      HTMLButtonElement,
      { readonly start: number; readonly width: number }
    >();
    let cursor = paddingLeft;
    buttons.forEach((button, index) => {
      if (index > 0) cursor += gap;
      const width = widthOf(button);
      positions.set(button, { start: cursor, width });
      cursor += width;
    });
    return {
      positions,
      scrollWidth: Math.ceil(cursor + paddingRight),
    };
  };

  Object.defineProperty(HTMLElement.prototype, 'clientWidth', {
    configurable: true,
    get(this: HTMLElement) {
      if (isHiddenContainer(this)) return 0;
      if (isVisibleContainer(this)) return currentClientWidth;
      return originalClientWidth?.get?.call(this) ?? 0;
    },
  });

  Object.defineProperty(HTMLElement.prototype, 'scrollWidth', {
    configurable: true,
    get(this: HTMLElement) {
      if (isHiddenContainer(this)) return 0;
      if (isVisibleContainer(this)) {
        return Math.max(currentClientWidth, measureButtons(this).scrollWidth);
      }
      return originalScrollWidth?.get?.call(this) ?? 0;
    },
  });

  HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
    if (isHiddenContainer(this)) return makeRect(0, 0, 0);
    if (isVisibleContainer(this)) return makeRect(left, currentClientWidth);
    const parent = this.parentElement;
    if (parent instanceof HTMLElement) {
      if (isHiddenContainer(parent)) return makeRect(0, 0, 0);
      if (isVisibleContainer(parent) && this instanceof HTMLButtonElement) {
        const entry = measureButtons(parent).positions.get(this);
        if (entry) {
          return makeRect(left + entry.start - parent.scrollLeft, entry.width);
        }
      }
    }
    return originalRect.call(this);
  };

  window.getComputedStyle = function (element: Element, pseudoElement?: string | null) {
    const computed = originalComputedStyle.call(window, element, pseudoElement);
    if (
      element instanceof HTMLElement &&
      isVisibleContainer(element) &&
      (paddingLeft > 0 || paddingRight > 0)
    ) {
      return new Proxy(computed, {
        get(target, prop, receiver) {
          if (prop === 'paddingLeft') return `${paddingLeft}px`;
          if (prop === 'paddingRight') return `${paddingRight}px`;
          const value = Reflect.get(target, prop, receiver);
          return typeof value === 'function' ? value.bind(target) : value;
        },
      });
    }
    return computed;
  };

  return {
    setClientWidth(nextWidth: number) {
      currentClientWidth = nextWidth;
    },
    restore() {
      if (originalClientWidth) {
        Object.defineProperty(HTMLElement.prototype, 'clientWidth', originalClientWidth);
      }
      if (originalScrollWidth) {
        Object.defineProperty(HTMLElement.prototype, 'scrollWidth', originalScrollWidth);
      }
      HTMLElement.prototype.getBoundingClientRect = originalRect;
      window.getComputedStyle = originalComputedStyle;
    },
  };
}
