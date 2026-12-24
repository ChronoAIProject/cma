import { useCallback, useRef, useState } from 'react';

/** Has to happen between the press and the message. `false` ends the press without a message. */
export type Preparation = () => Promise<boolean>;

/**
 * One press at a time. While something has to happen first, the text stays where it was written.
 * If nothing has to, the message starts within the press. Tells whether it was taken.
 */
export function usePreparedPress() {
  const [preparing, setPreparing] = useState(false);
  const working = useRef(false);
  const press = useCallback(async (preparations: readonly Preparation[], start: () => boolean) => {
    if (working.current) return false;
    if (preparations.length === 0) return start();
    working.current = true;
    setPreparing(true);
    try {
      for (const prepare of preparations) if (!(await prepare())) return false;
      return start();
    } finally {
      working.current = false;
      setPreparing(false);
    }
  }, []);
  return { preparing, press };
}
