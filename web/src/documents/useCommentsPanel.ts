import { useRef, useState, useSyncExternalStore, type RefObject } from 'react';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { usePresence } from '../ui/Presence';

const overlayQuery = '(max-width: 64rem)';
const isOverlay = () => window.matchMedia(overlayQuery).matches;
const subscribeOverlay = (notify: () => void) => {
  const media = window.matchMedia(overlayQuery);
  media.addEventListener('change', notify);
  return () => media.removeEventListener('change', notify);
};

export function useCommentsPanel(
  rootRef: RefObject<HTMLElement | null>,
  backButton: RefObject<HTMLButtonElement | null>,
  loaded: boolean,
) {
  const [open, setOpen] = useState(false);
  const { present } = usePresence(open);
  const narrow = useSyncExternalStore(subscribeOverlay, isOverlay, () => false);
  // The closing panel still covers the canvas until its exit frame leaves.
  const overlay = loaded && present && narrow;
  const button = useRef<HTMLButtonElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: open ? ['comments'] : [],
    fallbackRef: loaded ? button : backButton,
  });
  return {
    open,
    present,
    overlay,
    button,
    panelRef: itemRef('comments'),
    close: () => setOpen(false),
    toggle: () => setOpen((value) => !value),
  };
}
