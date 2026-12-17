import { useRef, useState, type RefObject } from 'react';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';

export function useCommentsPanel(
  rootRef: RefObject<HTMLElement | null>,
  backButton: RefObject<HTMLButtonElement | null>,
  loaded: boolean,
) {
  const [commentsOpen, setOpen] = useState(false);
  const commentsButton = useRef<HTMLButtonElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: commentsOpen ? ['comments'] : [],
    fallbackRef: loaded ? commentsButton : backButton,
  });
  const closeComments = () => setOpen(false);
  const toggleComments = () => {
    if (commentsOpen) closeComments();
    else setOpen(true);
  };
  return {
    commentsOpen,
    commentsButton,
    panelRef: itemRef('comments'),
    closeComments,
    toggleComments,
  };
}
