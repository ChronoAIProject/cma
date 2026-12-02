import { useEffect } from 'react';

export function useDraftReloadWarning(unsaved: boolean) {
  useEffect(() => (unsaved ? registerDraftReloadWarning() : undefined), [unsaved]);
}

export function registerDraftReloadWarning() {
  const warn = (event: BeforeUnloadEvent) => {
    event.preventDefault();
    event.returnValue = '';
  };
  window.addEventListener('beforeunload', warn);
  return () => window.removeEventListener('beforeunload', warn);
}
