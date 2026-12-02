import { useEffect, useState } from 'react';
import { isPageFocused, subscribeToPageFocus } from './pageFocus';

export function useDesktopClock() {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = () => {
      clearTimeout(timer);
      if (!isPageFocused()) return;
      const current = Date.now();
      setNow(current);
      timer = setTimeout(refresh, 60_000 - (current % 60_000));
    };
    const unsubscribe = subscribeToPageFocus(refresh);
    refresh();
    return () => {
      unsubscribe();
      clearTimeout(timer);
    };
  }, []);
  return now;
}
