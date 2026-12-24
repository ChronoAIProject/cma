import { useEffect, useState } from 'react';

/** The current time, renewed each second while `active` and the page is visible. */
export function useClock(active: boolean, sample = Date.now) {
  const [now, setNow] = useState(sample);
  useEffect(() => {
    if (!active) return;
    const tick = () => {
      if (!document.hidden) setNow(sample());
    };
    tick();
    const timer = setInterval(tick, 1000);
    window.addEventListener('focus', tick);
    return () => {
      clearInterval(timer);
      window.removeEventListener('focus', tick);
    };
  }, [active, sample]);
  return now;
}
