import { isFocusAvailable } from '../ui/plate';

export function focusRouteDestination(
  element: HTMLElement | null | undefined,
  options?: FocusOptions,
): boolean {
  if (!element || !isFocusAvailable(element)) return false;
  if (!element.hasAttribute('tabindex') && element.tabIndex < 0) {
    element.tabIndex = -1;
    element.addEventListener('blur', () => element.removeAttribute('tabindex'), { once: true });
  }
  element.focus(options);
  return element.ownerDocument.activeElement === element;
}
