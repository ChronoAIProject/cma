import { useCallback, useEffect, useRef, type RefObject } from 'react';
import { focusLostToDocument } from '../ui/focus';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { canRecoverFocusWithin, isFocusAvailable } from '../ui/plate';

type Service = 'agent-manager' | 'event-gateway';

const serviceLandmarks: Readonly<Record<Service, string>> = {
  'agent-manager': '#agent-manager-main',
  'event-gateway': '#event-gateway-main, #event-gateway-consumers-main',
};

export function useServiceArrivalFocus(
  shellRef: RefObject<HTMLDivElement | null>,
  service: Service | undefined,
  modalOpen: boolean,
) {
  const findFallback = useCallback(() => {
    const shell = shellRef.current;
    if (!shell || !service) return;
    return Array.from(shell.querySelectorAll<HTMLElement>(serviceLandmarks[service])).find(
      isFocusAvailable,
    );
  }, [service, shellRef]);
  useFocusRecovery({ rootRef: shellRef, keys: [], findFallback, active: !!service && !modalOpen });

  const previous = useRef(service);
  useEffect(() => {
    const from = previous.current;
    previous.current = service;
    const shell = shellRef.current;
    if (!shell || modalOpen || !service || !from || from === service) return;

    const document = shell.ownerDocument;
    const focusMain = () => {
      const active = document.activeElement;
      if (!focusLostToDocument() && active instanceof HTMLElement && isFocusAvailable(active)) {
        stop();
        return;
      }
      const main = findFallback();
      if (!main) return;
      stop();
      if (canRecoverFocusWithin(main)) main.focus();
    };
    const observer = new MutationObserver(focusMain);
    function stop() {
      observer.disconnect();
      document.removeEventListener('focusin', stop);
    }

    // The destination may mount after the route commits. Once it owns focus,
    // shared recovery carries it through any replacement of the landmark.
    document.addEventListener('focusin', stop);
    observer.observe(shell, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['hidden', 'inert'],
    });
    focusMain();
    return stop;
  }, [findFallback, modalOpen, service, shellRef]);
}
