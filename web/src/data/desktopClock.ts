import { focusManager } from '@tanstack/react-query';
import { useEffect, useState } from 'react';

export function useDesktopClock() {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = () => {
      clearTimeout(timer);
      if (!focusManager.isFocused()) return;
      const current = Date.now();
      setNow(current);
      timer = setTimeout(refresh, 60_000 - (current % 60_000));
    };
    const unsubscribe = focusManager.subscribe(refresh);
    refresh();
    return () => {
      unsubscribe();
      clearTimeout(timer);
    };
  }, []);
  return now;
}
