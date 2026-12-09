import { subscribeToPageFocus } from './pageFocus';
import { movingFocusFromPreview } from '../ui/focus';

/** Revalidate on a foreground return while leaving hidden tabs idle. */
export function subscribeForeground(refresh: () => void) {
  const foreground = () => {
    if (document.visibilityState !== 'hidden') refresh();
  };
  const windowFocused = () => {
    if (!movingFocusFromPreview) foreground();
  };
  const unsubscribe = subscribeToPageFocus((focused) => {
    if (focused) foreground();
  });
  window.addEventListener('focus', windowFocused);
  return () => {
    unsubscribe();
    window.removeEventListener('focus', windowFocused);
  };
}
