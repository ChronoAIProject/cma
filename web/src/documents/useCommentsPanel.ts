import { useRef, useState } from 'react';

export function useCommentsPanel() {
  const [commentsOpen, setOpen] = useState(false);
  const commentsButton = useRef<HTMLButtonElement>(null);
  const closeComments = () => {
    commentsButton.current?.focus();
    setOpen(false);
  };
  const toggleComments = () => {
    if (commentsOpen) closeComments();
    else setOpen(true);
  };
  return { commentsOpen, commentsButton, closeComments, toggleComments };
}
