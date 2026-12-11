import { subscribeToPageFocus } from './pageFocus';

export function subscribeForeground(refresh: () => void) {
  return subscribeToPageFocus((focused) => {
    if (focused) refresh();
  });
}
