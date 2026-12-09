import { focusManager } from '@tanstack/react-query';

export function subscribeToPageFocus(listener: (focused: boolean) => void) {
  return focusManager.subscribe(listener);
}

export function isPageFocused() {
  return focusManager.isFocused();
}
