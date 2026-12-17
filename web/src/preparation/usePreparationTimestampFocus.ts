import { useLayoutEffect, useRef } from 'react';
import { focusElement } from '../ui/focus/focusElement';

/** Restore an evidence timestamp when the same scoped view returns from read verification. */
export function usePreparationTimestampFocus(ready: boolean, checking: boolean) {
  const root = useRef<HTMLElement>(null);
  const timestamp = useRef<string>(undefined);
  useLayoutEffect(() => {
    const record = (event: FocusEvent) => {
      if (event.target === document.body) return;
      const target = event.target;
      timestamp.current =
        target instanceof HTMLTimeElement && root.current?.contains(target)
          ? target.dateTime
          : undefined;
    };
    const clear = () => {
      timestamp.current = undefined;
    };
    document.addEventListener('focusin', record);
    document.addEventListener('pointerdown', clear);
    return () => {
      document.removeEventListener('focusin', record);
      document.removeEventListener('pointerdown', clear);
    };
  }, []);
  useLayoutEffect(() => {
    if (checking) return;
    if (ready && timestamp.current && document.activeElement === document.body) {
      const time = Array.from(root.current?.querySelectorAll('time') ?? []).find(
        (element) => element.dateTime === timestamp.current,
      );
      focusElement(time, { preventScroll: true });
    }
    if (!ready) timestamp.current = undefined;
  }, [checking, ready]);
  return root;
}
