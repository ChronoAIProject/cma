import { useLayoutEffect, useRef } from 'react';
import { useSessionReadSignal } from '../auth/context';

export function useTaskHomeAdmission(allowed: boolean) {
  const signal = useSessionReadSignal();
  const current = useRef<(() => boolean) | undefined>(undefined);
  useLayoutEffect(() => {
    current.current = () => allowed && !signal?.aborted;
    return () => {
      current.current = undefined;
    };
  }, [allowed, signal]);
  return () => current.current?.() === true;
}
