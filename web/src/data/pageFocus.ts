import { focusManager } from '@tanstack/react-query';
import { useSyncExternalStore } from 'react';
import { movingFocusFromPreview } from '../ui/focus';

if (typeof window !== 'undefined') {
  window.addEventListener('focus', () => {
    if (!movingFocusFromPreview && !document.hidden && document.visibilityState !== 'hidden')
      focusManager.onFocus();
  });
}

export function subscribeToPageFocus(listener: (focused: boolean) => void) {
  return focusManager.subscribe(listener);
}

export function isPageFocused() {
  return focusManager.isFocused();
}

export function usePageFocused() {
  return useSyncExternalStore(subscribeToPageFocus, isPageFocused);
}
