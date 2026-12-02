import { isFocusAvailable } from '../plate';

export function focusElement(element: HTMLElement | null | undefined, options?: FocusOptions) {
  if (element && isFocusAvailable(element)) element.focus(options);
}
