import { useEffect, useState } from 'react';

export function useProvisioningClock(active: boolean, sample = Date.now) {
  const [now, setNow] = useState(sample);
  useEffect(() => {
    if (!active) return;
    let timer: ReturnType<typeof setInterval> | undefined;
    const sync = () => {
      clearInterval(timer);
      if (document.hidden) return;
      setNow(sample());
      timer = setInterval(() => setNow(sample()), 1000);
    };
    sync();
    document.addEventListener('visibilitychange', sync);
    window.addEventListener('focus', sync);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', sync);
      window.removeEventListener('focus', sync);
    };
  }, [active, sample]);
  return now;
}
