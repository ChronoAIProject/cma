import { useEffect } from 'react';

export function useCommandShortcut(toggle: () => void, enabled = true) {
  useEffect(() => {
    if (!enabled) return;
    const onKeyDown = (event: KeyboardEvent) => {
      // During composition, the chord can belong to the input method.
      if (event.isComposing || event.altKey || event.shiftKey) return;
      if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== 'k') return;
      const target = event.target;
      if (
        !event.metaKey &&
        /Mac|iPhone|iPad/.test(navigator.userAgent) &&
        target instanceof HTMLElement &&
        (target.isContentEditable || target.matches('textarea, input:not([readonly])'))
      )
        return;
      event.preventDefault();
      toggle();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [toggle, enabled]);
}
