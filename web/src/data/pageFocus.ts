import { focusManager } from '@tanstack/react-query';
import { useSyncExternalStore } from 'react';
import { movingFocusFromPreview } from '../ui/focus';

focusManager.setEventListener((notify) => {
  if (typeof document === 'undefined') return;
  const visibility = () => notify(!document.hidden && document.visibilityState !== 'hidden');
  const focus = () => {
    if (!movingFocusFromPreview && !document.hidden && document.visibilityState !== 'hidden')
      notify();
  };
  document.addEventListener('visibilitychange', visibility);
  window.addEventListener('focus', focus);
  return () => {
    document.removeEventListener('visibilitychange', visibility);
    window.removeEventListener('focus', focus);
  };
});

export function subscribeToPageFocus(listener: (focused: boolean) => void) {
  return focusManager.subscribe(listener);
}

export function isPageFocused() {
  return focusManager.isFocused();
}

export function usePageFocused() {
  return useSyncExternalStore(subscribeToPageFocus, isPageFocused);
}
