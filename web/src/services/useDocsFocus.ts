import { useContext, useLayoutEffect, type RefObject } from 'react';
import type { DocsView } from '../routing/routes';
import { RouteNavigationContext } from '../routing/RouteNavigation';
import { onArrival } from '../routing/navigation';
import { focusTarget } from '../ui/focus';
import { canRecoverFocusWithin } from '../ui/plate';

export function useDocsFocus(
  heading: RefObject<HTMLHeadingElement | null>,
  view?: DocsView,
  article?: RefObject<HTMLElement | null>,
) {
  const navigation = useContext(RouteNavigationContext);
  useLayoutEffect(() => {
    const arrive = (initial = false) => {
      const fragment = article && window.location.hash.slice(1);
      let target: HTMLElement | null = null;
      if (fragment) {
        let id: string;
        try {
          id = decodeURIComponent(fragment);
        } catch (error) {
          if (error instanceof URIError) return;
          throw error;
        }
        target = document.getElementById(id);
        if (!target || !article.current?.contains(target)) return;
        target.scrollIntoView?.({ block: 'start' });
      } else if (initial && !navigation) {
        // RouteBoundary owns heading focus when application navigation is present.
        target = heading.current;
      }
      if (!target || !canRecoverFocusWithin(target)) return;
      if (!target.hasAttribute('tabindex')) target.setAttribute('tabindex', '-1');
      focusTarget(target, { preventScroll: Boolean(fragment) });
    };

    // The browser can look for the fragment before the lazy Markdown mounts.
    arrive(true);
    if (!article) return;
    let pending: number | undefined;
    const scheduleArrival = () => {
      // The browser restores the scroll position after it reports a traversal.
      window.clearTimeout(pending);
      pending = window.setTimeout(arrive, 0);
    };
    const stop = onArrival(scheduleArrival);
    return () => {
      window.clearTimeout(pending);
      stop();
    };
  }, [article, heading, navigation, view]);
}
