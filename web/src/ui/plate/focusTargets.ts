/** A connected element in an interactive, visible part of the document. */
export function isFocusAvailable(element: HTMLElement): boolean {
  if (!element.isConnected || element.matches(':disabled, input[type="hidden"]')) return false;
  if (element.closest('[hidden], [inert]')) return false;
  if (element.checkVisibility) {
    return element.checkVisibility({ visibilityProperty: true });
  }
  const view = element.ownerDocument.defaultView;
  const visibility = view?.getComputedStyle(element).visibility;
  if (visibility === 'hidden' || visibility === 'collapse') return false;
  for (let current: HTMLElement | null = element; current; current = current.parentElement) {
    if (view?.getComputedStyle(current).display === 'none') return false;
  }
  return true;
}

/** Sequential keyboard stops, including positive tabindex in browser order. */
export function focusable(root: HTMLElement): HTMLElement[] {
  const elements = Array.from(
    root.querySelectorAll<HTMLElement>(
      'a[href], button, input, select, textarea, summary, [tabindex], [contenteditable="true"]',
    ),
  ).filter((element) => element.tabIndex >= 0 && isFocusAvailable(element));
  const order = (element: HTMLElement) => element.tabIndex || Infinity;
  return elements.sort((first, second) => order(first) - order(second));
}

export function activeControl(document: Document): HTMLElement | null {
  const active = document.activeElement;
  return active instanceof HTMLElement &&
    active !== document.body &&
    active !== document.documentElement
    ? active
    : null;
}

export function tryFocus(target?: HTMLElement | null): boolean {
  if (
    !target ||
    target === target.ownerDocument.body ||
    target === target.ownerDocument.documentElement ||
    !isFocusAvailable(target)
  )
    return false;
  target.focus();
  return target.ownerDocument.activeElement === target;
}

export type FocusTarget = () => HTMLElement | null;

export function focusInitial(panel: HTMLElement, resolve?: FocusTarget): void {
  const requested = resolve?.();
  if (requested && !panel.contains(requested)) {
    if (import.meta.env.DEV)
      console.error('A plate initial focus target must be inside its panel.');
  } else if (tryFocus(requested)) {
    return;
  }
  for (const marked of panel.querySelectorAll<HTMLElement>('[data-initial-focus="true"]')) {
    if (tryFocus(marked)) return;
  }
  if (!focusable(panel).some(tryFocus)) tryFocus(panel);
}

export function nextAfterAnchor(
  stops: readonly HTMLElement[],
  anchor: HTMLElement,
  trigger: HTMLElement | null,
  backwards: boolean,
): HTMLElement | undefined {
  const index = trigger ? stops.indexOf(trigger) : -1;
  if (index >= 0) return stops[index + (backwards ? -1 : 1)];
  const direction = backwards ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING;
  const ordered = backwards ? [...stops].reverse() : stops;
  return ordered.find(
    (stop) => !anchor.contains(stop) && Boolean(anchor.compareDocumentPosition(stop) & direction),
  );
}
