import { useEffect, useState } from 'react';

export function useRetryCooldown(retryAt: number | undefined): boolean {
  const [elapsed, setElapsed] = useState<number>();
  useEffect(() => {
    if (retryAt === undefined || retryAt === elapsed) return;
    const wake = () => {
      const remaining = retryAt - Date.now();
      if (remaining <= 0) setElapsed(retryAt);
      else timer = setTimeout(wake, remaining);
    };
    let timer = setTimeout(wake, Math.max(0, retryAt - Date.now()));
    return () => clearTimeout(timer);
  }, [retryAt, elapsed]);
  return retryAt !== undefined && retryAt !== elapsed;
}
