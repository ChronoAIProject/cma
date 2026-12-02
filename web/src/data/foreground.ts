import { subscribeToPageFocus } from './pageFocus';

/** Revalidate on a foreground return while leaving hidden tabs idle. */
export function subscribeForeground(refresh: () => void) {
  const foreground = () => {
    if (document.visibilityState !== 'hidden') refresh();
  };
  const unsubscribe = subscribeToPageFocus((focused) => {
    if (focused) foreground();
  });
  window.addEventListener('focus', foreground);
  return () => {
    unsubscribe();
    window.removeEventListener('focus', foreground);
  };
}
