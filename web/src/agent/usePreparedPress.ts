import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import type { MessagePress } from './ComposerProps';
import { MESSAGE_NOT_SENT } from './controllerError';

const TEXT_CHANGED =
  'Your message wasn’t sent, because you changed it. Send it again when it is ready.';

/**
 * Has to happen between the press and the message. `false` ends the press without a message. The
 * signal says that the press has ended before that.
 */
export type Preparation = (ended: AbortSignal) => Promise<boolean>;

/** A press that waits, for the message box. */
export interface WaitingPress {
  /** Where the text that waits stands. Nothing if no press waits. */
  readonly text?: 'in-box' | 'elsewhere';
  /** Why the last press that had to wait ended without a message, if nothing else says it. */
  readonly notSent?: string;
  /** The box has another text now, so a press that waits with the one before ends. */
  readonly onTextChange: () => void;
}

interface Waiting {
  readonly current: () => boolean;
  readonly end: AbortController;
  /** Meanwhile no message could be sent. */
  interrupted: boolean;
}

/**
 * One press at a time. While something has to happen first, the text stays where it was written.
 * If nothing has to, the message starts within the press. Tells whether it was taken.
 */
export function usePreparedPress(canSend: boolean) {
  const [text, setText] = useState<WaitingPress['text']>();
  const [notSent, setNotSent] = useState<string>();
  const waiting = useRef<Waiting>(undefined);
  useLayoutEffect(() => {
    if (!canSend && waiting.current) waiting.current.interrupted = true;
  }, [canSend]);
  const press = useCallback(
    async (
      preparations: readonly Preparation[],
      start: () => boolean,
      { fromBox, current }: Pick<MessagePress, 'fromBox' | 'current'>,
    ) => {
      if (waiting.current) return false;
      setNotSent(undefined);
      if (preparations.length === 0) return start();
      const own: Waiting = { current, end: new AbortController(), interrupted: false };
      const { signal } = own.end;
      waiting.current = own;
      setText(fromBox ? 'in-box' : 'elsewhere');
      let prepared = false;
      try {
        for (const prepare of preparations) {
          prepared = (await prepare(signal)) && !signal.aborted;
          if (!prepared) break;
        }
      } finally {
        // After its end another press can wait here.
        if (waiting.current === own) {
          waiting.current = undefined;
          setText(undefined);
        }
      }
      if (signal.aborted) return false;
      const taken = prepared && current() && start();
      if (!taken && (own.interrupted || !current())) setNotSent(MESSAGE_NOT_SENT);
      return taken;
    },
    [],
  );
  const onTextChange = useCallback(() => {
    const own = waiting.current;
    if (!own || own.current()) return;
    waiting.current = undefined;
    setText(undefined);
    setNotSent(TEXT_CHANGED);
    own.end.abort();
  }, []);
  const shown: WaitingPress = { text, notSent, onTextChange };
  return { preparing: text !== undefined, waiting: shown, press };
}
