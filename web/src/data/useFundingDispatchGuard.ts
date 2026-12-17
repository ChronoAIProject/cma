import { useCallback, useLayoutEffect, useRef } from 'react';
import { useSandboxFunding, type SandboxFunding } from './sandboxStanding';

export function useFundingDispatchGuard() {
  const funding = useSandboxFunding();
  const current = useRef<{ readonly funding: SandboxFunding | undefined } | undefined>(undefined);
  useLayoutEffect(() => {
    current.current = { funding };
    return () => {
      current.current = undefined;
    };
  }, [funding]);
  return useCallback(() => {
    const view = current.current;
    return view !== undefined && (view.funding?.canSpend() ?? true);
  }, []);
}
