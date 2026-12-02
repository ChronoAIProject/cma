import { useEffect, type RefObject } from 'react';
import { isFocusAvailable } from '../plate';

export function useFocusOnMount(target: RefObject<HTMLElement | null>) {
  useEffect(() => {
    const element = target.current;
    if (element && isFocusAvailable(element)) element.focus({ preventScroll: true });
  }, [target]);
}
