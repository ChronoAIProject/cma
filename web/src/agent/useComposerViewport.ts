import { useCallback } from 'react';

/** Some mobile browsers resize only the visible viewport when the keyboard opens. */
export function useComposerViewport() {
  return useCallback((surface: HTMLElement | null) => {
    const viewport = window.visualViewport;
    if (!surface || !viewport) return;
    const clear = () => {
      surface.style.removeProperty('max-block-size');
      surface.removeAttribute('data-compact-composer');
    };
    let keyboardVisible = false;
    const update = () => {
      if (viewport.scale !== 1 || viewport.height >= document.documentElement.clientHeight) {
        keyboardVisible = false;
        clear();
        return;
      }
      if (!keyboardVisible && !surface.querySelector('.agent-composer textarea:focus')) return;
      // Tapping Send may blur the editor before the keyboard finishes closing.
      keyboardVisible = true;
      const visibleBottom = viewport.offsetTop + viewport.height;
      const available = Math.max(0, visibleBottom - surface.getBoundingClientRect().top);
      surface.style.maxBlockSize = `${available}px`;
      surface.toggleAttribute('data-compact-composer', viewport.height <= 440);
    };
    surface.addEventListener('focusin', update);
    viewport.addEventListener('resize', update);
    viewport.addEventListener('scroll', update);
    update();
    return () => {
      surface.removeEventListener('focusin', update);
      viewport.removeEventListener('resize', update);
      viewport.removeEventListener('scroll', update);
      clear();
    };
  }, []);
}
